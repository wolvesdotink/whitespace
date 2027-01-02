// Publishing a post with images, videos and sound: upload each original to
// the hub's hosted provider over the storage HTTP binding, register the media
// manifest, publish the post. One value, `PendingPost`, holds everything a retry
// needs, and `publishPost` advances it from wherever it stopped, so running
// it again, or after any lost answer, ends with one manifest, one post and
// no upload of an object the provider holds. Every new value is one
// revision past the one before, and the store keeps it only if it still
// holds that one, so one run, or one abandon, advances a value at a time.
// The README ("The state machine") names every state and answer.

import {
  ACCOUNT_CLOSED,
  ACCOUNT_SUSPENDED,
  type ApiClient,
  type ApiError,
  ApiProblem,
  type CollaborationProblemCode,
  collaborationProblemCodes,
  DEVICE_PAUSED,
  type FetchFunction,
  isApiError,
  knownCode,
  type MediaProblemCode,
  mediaProblemCodes,
  type OrganisationProblemCode,
  organisationProblemCodes,
  type PostProblemCode,
  postProblemCodes,
} from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import type {
  AspectRatioCode,
  Clock,
  DraftBlock,
  DraftCover,
  DraftFault,
  DraftSound,
  DraftVideo,
  NewPostBody,
  PostDraft,
  Session,
  SharedDraftContent,
  UnixSeconds,
  WhitespaceCrypto,
} from "./core.ts";
import { CryptoError } from "./errors.ts";

/** The role code of an original (storage protocol section 7.2). */
const ORIGINAL = 1;

/** The media types of the clean copies of a video and of a file of sound. */
const VIDEO = "video/mp4";
const SOUND = "audio/mp4";

/** The media type codes of the files that the hub scans on request (storage protocol section 7.1). */
const SCANNED: Readonly<Record<string, number>> = { [VIDEO]: 16, [SOUND]: 20 };

/**
 * The size of one part of a video or a file of sound (binding section 5.8).
 * What arrived of a part that broke off stays, so its size costs nothing
 * after a cut. It decides how often the person sees how far the upload is.
 */
const PART_BYTES = 4 * 1024 * 1024;

/** The headers and the type of an upload (binding sections 5.2 and 5.8). */
const GRANT = "Whitespace-Grant";
const UPLOAD_OFFSET = "Whitespace-Upload-Offset";
const OCTETS = "application/octet-stream";

/** Upload rounds of `grant_in_use` then `404` before a new grant (binding section 5.5). */
const MAX_ROUNDS = 3;

/**
 * Answers `size_mismatch` or `hash_mismatch` to uploads of one original
 * before the run stops with `bytes_altered`. The bytes match the content id
 * here before each upload, so each such answer means that something on the
 * way changed them; three in a row is no chance.
 */
const MAX_ALTERED = 3;

/** The wait, in seconds, when an answer asks for one and names none. */
const DEFAULT_WAIT = 5;

/** The longest wait this module passes on from a `Retry-After`. */
const MAX_WAIT = 300;

/**
 * The most seconds between the device time stored as `sentAt` and the
 * signed time of the request sent after it: the signer reads the clock
 * right after the save that stores `sentAt` answers, and `stamp` stores
 * again until a save answers within `SIGNED_WITHIN - 1` seconds, plus one
 * for a second that turns in between.
 */
const SIGNED_WITHIN = 10;

/**
 * The hub's window for the signed time of a request, in seconds: it
 * refuses one with `expired` once its clock reads more than this after the
 * signed time, and with `not_yet_valid` while the signed time is more than
 * this after its clock (identity protocol section 10.6).
 */
const MAX_SKEW = 300;

/**
 * The hub's `WS_API_REQUEST_TIMEOUT_SECS` this module assumes: its
 * default. A handler that accepted a request may commit until this long
 * after it started, when the timeout layer drops it
 * (`middleware::timeout` in `bins/ws-api`). The client cannot read the
 * operator's setting. A test ties this to the default in the settings
 * table of the root README.
 */
export const HUB_REQUEST_TIMEOUT_SECS = 30;

/**
 * How long after `sentAt` a copy of a signed request may still commit,
 * in seconds by the hub's clock:
 *
 * - The signed time is at most `SIGNED_WITHIN` seconds after `sentAt`.
 * - The hub checks the age when the request reaches the handler
 *   (`check_fresh` in `crates/modules/identity/src/store.rs`), and takes
 *   it while its clock, in whole seconds, reads at most `MAX_SKEW` after
 *   the signed time: so until one second later than that.
 * - The handler may commit until `HUB_REQUEST_TIMEOUT_SECS` after it
 *   started, which was before the check.
 *
 * 10 + 300 + 1 + 30 = 341.
 */
const LAST_COMMIT_SECS = SIGNED_WITHIN + MAX_SKEW + 1 + HUB_REQUEST_TIMEOUT_SECS;

/**
 * The hub's time, by the `Date` of its answer to `GET /posts/{post_id}`,
 * from which a 404 shows that no copy of a text post sent at `sentAt` can
 * still be published: `LAST_COMMIT_SECS`, and `HUB_REQUEST_TIMEOUT_SECS`
 * once more, since the handler of the read may look for the post up to
 * that long before the answer gets its `Date`. 341 + 30 = 371.
 */
export const POST_SETTLED_SECS = LAST_COMMIT_SECS + HUB_REQUEST_TIMEOUT_SECS;

/**
 * How long after `sentAt`, by the device clock, a registration may still
 * change the hub's state: `LAST_COMMIT_SECS`, plus `MAX_SKEW` because the
 * device clock may run that far ahead of the hub's. The deletion that
 * `giveUp` sends from then on is signed by the device clock, and the hub
 * refuses it with `not_yet_valid` while the device clock runs further
 * ahead, so a wrong device clock makes the answer late, not wrong.
 * 341 + 300 = 641.
 */
export const LATE_REQUEST_SECS = LAST_COMMIT_SECS + MAX_SKEW;

/** The provider that a manifest names for what a grant uploads. */
export interface GrantProvider {
  readonly id: string;
  readonly baseUrl: string;
  /** Set if it is the person's own storage node. */
  readonly own?: true;
}

/** One image of a pending post: the original described, and how the post shows it. */
export interface PendingImage {
  /** The content id of the original, 66 lowercase hex digits. */
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: string;
  readonly width: number;
  readonly height: number;
  readonly aspectRatio: AspectRatioCode;
  readonly altText: string;
}

/** What a draft states of a file, with its content ids as 66 lowercase hex digits. */
type Stored<T> = { readonly [K in keyof T]: T[K] extends Uint8Array ? string : T[K] };

/** A file of sound of a draft, with its cover if it has one. */
type PendingSound = Stored<Omit<DraftSound, "cover">> & { readonly cover?: Stored<DraftCover> };

export type PendingBlock =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "image"; readonly image: PendingImage }
  | { readonly kind: "video"; readonly video: Stored<DraftVideo> }
  | { readonly kind: "sound"; readonly sound: PendingSound };

/** One file to upload. */
type Original = Pick<PendingImage, "contentId" | "size" | "mediaType">;

/**
 * Where one original stands. `altered` counts the uploads of it the
 * provider answered with `size_mismatch` or `hash_mismatch`, across grants
 * and runs.
 */
export type UploadState =
  /** No grant yet, or the last one is spent. */
  | { readonly step: "needs_grant"; readonly altered: number }
  /**
   * A grant from the hub. `sent` is true once an upload under it may have
   * reached the provider, so a later run asks the provider first instead
   * of sending the bytes again. `rounds` counts `grant_in_use` answers
   * followed by `404`. `via` is the address to upload to if it is not that of
   * the provider: Whitespace, which sends a video or a file of sound on to the
   * person's own storage node. With `parts` a video or a file of sound goes in
   * parts, and the provider has at least its first `reached` bytes, unless it
   * let go of them.
   */
  | {
      readonly step: "granted";
      readonly via?: string;
      readonly grant: string;
      readonly grantId: string;
      readonly expiresAt: number;
      readonly sent: boolean;
      readonly rounds: number;
      readonly altered: number;
      readonly parts?: true;
      readonly reached?: number;
    }
  /** The provider holds the object. */
  | { readonly step: "held" };

type Granted = Extract<UploadState, { step: "granted" }>;

/**
 * A signed manifest, and what the hub may know of it.
 *
 * - `registered`: the hub accepted it.
 * - `sentAt`: the device time before the latest registration of it whose
 *   answer did not come, or came as a server failure, or null if none
 *   did. A copy of that request may still reach the hub until `sentAt`
 *   plus `LATE_REQUEST_SECS`. While it is null and `registered` is false,
 *   the hub has no copy and will get none.
 */
export interface PendingManifest {
  readonly envelope: string;
  readonly id: string;
  readonly registered: boolean;
  readonly sentAt: number | null;
  /** The organisation whose manifest it is, or null for the person's own. */
  readonly organisation: string | null;
  /** The key id of its signer, hex. No other key signs a post that names it. */
  readonly signer: string;
}

/**
 * The signed post. `sentAt` is the device time before the latest copy of
 * it whose answer did not come, or came as a server failure, or null if
 * none did: a copy may still be published until the hub's clock reads
 * `sentAt` plus `POST_SETTLED_SECS`.
 */
export interface PendingSignedPost {
  readonly envelope: string;
  readonly id: string;
  readonly sentAt: number | null;
}

/**
 * Everything a retry of a publication needs, as plain JSON: store it with
 * `JSON.stringify` and give it back to `publishPost` as it was. The image
 * bytes are not in it: `publishPost` asks for them by content id.
 */
export interface PendingPost {
  readonly format: 1;
  /**
   * The number of this value: 0 from `preparePost`, and one more for each
   * value made from it. See `PublishOptions.save` for what a store does
   * with it.
   */
  readonly revision: number;
  /**
   * True once `abandonPost` took the value. `publishPost` then sends
   * nothing and answers `abandoned`, and `revisePost` refuses.
   */
  readonly abandoned: boolean;
  readonly blocks: readonly PendingBlock[];
  readonly language: string | null;
  readonly paidPartnership: boolean;
  /**
   * Where the hub shows the post from its publication on, or null for the
   * author's profile alone. No signature covers it.
   */
  readonly pages: PostPages | null;
  /** Whose comments the post takes from its publication on, or null for everyone's. No signature covers it. */
  readonly comments: CommentLimit | null;
  /** What the post is about from its publication on, or null for no topic. No signature covers it. */
  readonly topic: PostTopic | null;
  /** Whether it is a highlight of its author, which no list of posts holds. No signature covers it. */
  readonly highlight: boolean;
  /** The organisation the post is by, 32 lowercase hex digits, or null for the person. */
  readonly organisation: string | null;
  /**
   * The part of a collaboration it is a draft of. The run then submits it to
   * the other side, and nothing is published. Null for any other post.
   */
  readonly part: PartOfTerms | null;
  /**
   * The request whose partnership it counts for, 32 lowercase hex digits, or
   * null for none. No signature covers it.
   */
  readonly partnership: string | null;
  /** The draft of `organisation` that the run saves, or that ends with the post, or null. */
  readonly shared: SharedDraftOf | null;
  /** The hosted provider the grants name, once the first grant arrived. */
  readonly provider: GrantProvider | null;
  /** By content id, one per original. */
  readonly uploads: Readonly<Record<string, UploadState>>;
  /** The signed manifest, once signed. */
  readonly manifest: PendingManifest | null;
  /**
   * The signed post, from its signing until an answer proves that the hub
   * holds no copy of it and never will (`postAnswers`). While it is set the
   * hub may have published it, so nothing else is signed in its place.
   */
  readonly post: PendingSignedPost | null;
  /**
   * Manifests this value signed, may have sent, and gave up: the next run
   * or `abandonPost` deletes them at the hub. One never sent is dropped
   * when it is given up.
   */
  readonly retired: readonly PendingManifest[];
}

/** The pages a post shows on, as `PUT /posts/{post_id}` takes them. */
export type PostPages = NonNullable<NewPostBody["pages"]>;

/** Whose comments a new post takes, as `PUT /posts/{post_id}` takes it. */
export type CommentLimit = NonNullable<NewPostBody["comments"]>;

/** Where `POST /collaborations/requests/{id}/drafts` puts a draft. */
export interface PartOfTerms {
  /** The request, 32 lowercase hex digits. */
  readonly request: string;
  /** The version of its terms that holds. */
  readonly number: number;
  /** The place of the part in that version, from 0. */
  readonly part: number;
}

/** A draft that the members of an organisation share. */
export interface SharedDraftOf {
  /** 32 lowercase hex digits. */
  readonly id: string;
  /** The version that the person read, or null for a draft that is new. */
  readonly version: number | null;
  /** Whether the run saves the draft for the members, and signs and publishes no post. */
  readonly saves: boolean;
  /**
   * The id of the upload list that this version names, if it holds the files
   * of the pending post and no other. A save then names it again and uploads
   * nothing, also on a device without the key of the organisation.
   */
  readonly list: string | null;
}

/** What a new post is about, as `PUT /posts/{post_id}` takes it. */
export type PostTopic = NonNullable<NewPostBody["topic"]>;

/**
 * What a person means to publish, and where. Without `pages`, on their
 * profile alone; without `comments`, for comments of everyone; without
 * `topic`, about none. With
 * `organisation` it is by that one, and shows on its page.
 *
 * `heldAt` is the provider, 64 lowercase hex digits, that holds every file
 * of the draft already, as that of a live story holds its photo. The run
 * then registers them without an upload, and uploads what the hub says
 * that it lacks.
 *
 * With `part` it is a draft of that part, which only the other side reads.
 * With `shared` it comes from that draft of `organisation`, or is one.
 * With `partnership` it counts for that one: the hub then asks for the label,
 * and takes neither `pages` nor `highlight`.
 */
export type PlacedDraft = PostDraft & {
  readonly pages?: PostPages | null;
  readonly comments?: CommentLimit | null;
  readonly topic?: PostTopic | null;
  readonly highlight?: boolean;
  readonly organisation?: string | null;
  readonly heldAt?: string | null;
  readonly part?: PartOfTerms | null;
  readonly partnership?: string | null;
  readonly shared?: SharedDraftOf | null;
};

/** What `preparePost` and `revisePost` return. */
export type Prepared =
  | { readonly ok: true; readonly pending: PendingPost }
  | {
      readonly ok: false;
      readonly fault: DraftFault | { readonly code: "post_signed" | "abandoned" };
    };

function draftBlock(block: PendingBlock): DraftBlock {
  switch (block.kind) {
    case "text":
      return block;
    case "image":
      return { ...block, image: { ...block.image, contentId: fromHex(block.image.contentId) } };
    case "video": {
      const { video } = block;
      const ids = { contentId: fromHex(video.contentId), poster: fromHex(video.poster) };
      return { ...block, video: { ...video, ...ids } };
    }
    case "sound": {
      const { cover, ...sound } = block.sound;
      return {
        ...block,
        sound: {
          ...sound,
          contentId: fromHex(sound.contentId),
          ...(cover && { cover: { ...cover, contentId: fromHex(cover.contentId) } }),
        },
      };
    }
  }
}

function draftOf({
  blocks,
  language,
  paidPartnership,
}: Pick<PendingPost, "blocks" | "language" | "paidPartnership">): PostDraft {
  const draft = blocks.map(draftBlock);
  return { blocks: draft, paidPartnership, ...(language !== null && { language }) };
}

function pendingBlock(block: DraftBlock): PendingBlock {
  switch (block.kind) {
    case "text":
      return Object.freeze({ kind: "text", text: block.text });
    case "image":
      return Object.freeze({
        kind: "image",
        image: Object.freeze({
          contentId: toHex(block.image.contentId),
          size: block.image.size,
          mediaType: block.image.mediaType,
          width: block.image.width,
          height: block.image.height,
          aspectRatio: block.image.aspectRatio,
          altText: block.image.altText ?? "",
        }),
      });
    case "video": {
      const { video } = block;
      const ids = { contentId: toHex(video.contentId), poster: toHex(video.poster) };
      return Object.freeze({ kind: "video", video: Object.freeze({ ...video, ...ids }) });
    }
    case "sound": {
      const { cover, ...sound } = block.sound;
      const ofCover = cover && Object.freeze({ ...cover, contentId: toHex(cover.contentId) });
      return Object.freeze({
        kind: "sound",
        sound: Object.freeze({
          ...sound,
          contentId: toHex(sound.contentId),
          ...(ofCover && { cover: ofCover }),
        }),
      });
    }
  }
}

/** The files a block names, a poster after its video and a cover after its sound. */
function originalsOf(block: PendingBlock): Original[] {
  switch (block.kind) {
    case "text":
      return [];
    case "image":
      return [block.image];
    case "video": {
      const { contentId, size, poster, posterSize } = block.video;
      return [
        { contentId, size, mediaType: VIDEO },
        { contentId: poster, size: posterSize, mediaType: "image/jpeg" },
      ];
    }
    case "sound": {
      const { contentId, size, cover } = block.sound;
      const file = { contentId, size, mediaType: SOUND };
      return cover === undefined ? [file] : [file, { ...cover, mediaType: "image/jpeg" }];
    }
  }
}

function originals(blocks: readonly PendingBlock[]): Original[] {
  return blocks.flatMap(originalsOf);
}

/** The video or the sound of `block` as a shared draft holds it, or null for another block. */
function sharedRecording(block: PendingBlock): SharedDraftContent["recording"] {
  switch (block.kind) {
    case "text":
    case "image":
      return null;
    case "video": {
      const { contentId, width, height, durationMillis, poster, altText } = block.video;
      const file = { original: contentId, width, height, duration_ms: durationMillis };
      return { kind: "video", ...file, poster, alt_text: altText ?? "" };
    }
    case "sound": {
      const { contentId, durationMillis, title, cover } = block.sound;
      const file = { original: contentId, duration_ms: durationMillis, title };
      const beside = { cover: cover?.contentId ?? null, cover_alt_text: cover?.altText ?? "" };
      return { kind: "sound", ...file, ...beside };
    }
  }
}

/** Whether two lists name the same originals with the same sizes and types. */
function sameOriginals(a: readonly Original[], b: readonly Original[]): boolean {
  const key = (one: Original) => `${one.contentId}/${one.size}/${one.mediaType}`;
  const left = a.map(key).sort();
  const right = b.map(key).sort();
  return left.length === right.length && left.every((item, i) => item === right[i]);
}

/**
 * A new pending post for `draft`, after the checks of `checkPostDraft`: a
 * fault comes back before anything is uploaded. The image bytes stay with
 * the caller, who gives them to `publishPost` by content id.
 */
export function preparePost(crypto: WhitespaceCrypto, draft: PlacedDraft): Prepared {
  const fault = crypto.checkPostDraft(draft);
  if (fault !== null) return { ok: false, fault };
  const blocks = Object.freeze(draft.blocks.map(pendingBlock));
  const heldAt = draft.heldAt ?? null;
  const uploads: Record<string, UploadState> = {};
  for (const { contentId } of originals(blocks))
    uploads[contentId] = heldAt === null ? { step: "needs_grant", altered: 0 } : { step: "held" };
  return {
    ok: true,
    pending: Object.freeze({
      format: 1,
      revision: 0,
      abandoned: false,
      blocks,
      language: draft.language ?? null,
      paidPartnership: draft.paidPartnership ?? false,
      pages: draft.pages ?? null,
      comments: draft.comments ?? null,
      topic: draft.topic ?? null,
      highlight: draft.highlight ?? false,
      organisation: draft.organisation ?? null,
      part: draft.part ?? null,
      partnership: draft.partnership ?? null,
      shared: draft.shared ?? null,
      // Nothing goes to an address before a grant names it.
      provider: heldAt === null ? null : { id: heldAt, baseUrl: "" },
      uploads: Object.freeze(uploads),
      manifest: null,
      post: null,
      retired: Object.freeze([]),
    }),
  };
}

/**
 * `pending` with `draft` as what the person means to publish now.
 *
 * Text, alt text, language, label, pages, whose comments it takes and its
 * topic may change at any step before the post is signed: the manifest stays. A change of the files keeps the uploads of
 * the originals that stay, and gives up the manifest, which `abandonPost`
 * or the next `publishPost` deletes at the hub. Another author keeps neither,
 * since the uploads count for the account that asked for them. Once the post is signed it
 * may be published, so a revision fails with `post_signed` until an answer
 * of the hub proved that it holds no copy (`postAnswers`). An abandoned
 * value fails with `abandoned`. The new value is one revision past
 * `pending`, for the store's compare and set.
 */
export function revisePost(
  crypto: WhitespaceCrypto,
  pending: PendingPost,
  draft: PlacedDraft,
): Prepared {
  if (pending.abandoned) return { ok: false, fault: { code: "abandoned" } };
  if (pending.post !== null) return { ok: false, fault: { code: "post_signed" } };
  const prepared = preparePost(crypto, draft);
  if (!prepared.ok) return prepared;
  const next = prepared.pending;
  if (next.organisation !== pending.organisation) {
    const { revision, retired } = { revision: pending.revision + 1, retired: retire(pending) };
    return { ok: true, pending: Object.freeze({ ...next, revision, retired }) };
  }
  const revised = {
    ...pending,
    revision: pending.revision + 1,
    blocks: next.blocks,
    language: next.language,
    paidPartnership: next.paidPartnership,
    pages: next.pages,
    comments: next.comments,
    highlight: next.highlight,
    topic: next.topic,
    part: next.part,
    partnership: next.partnership,
    shared: next.shared,
  };
  if (sameOriginals(originals(pending.blocks), originals(next.blocks))) {
    return { ok: true, pending: Object.freeze(revised) };
  }
  const uploads: Record<string, UploadState> = {};
  for (const id of Object.keys(next.uploads)) {
    uploads[id] = pending.uploads[id] ?? { step: "needs_grant", altered: 0 };
  }
  return {
    ok: true,
    pending: Object.freeze({
      ...revised,
      uploads: Object.freeze(uploads),
      manifest: null,
      retired: retire(pending),
    }),
  };
}

/** The retired manifests of `pending` with its manifest given up too. */
function retire(pending: PendingPost): readonly PendingManifest[] {
  const manifest = pending.manifest;
  // A manifest the hub has no copy of, and will get none of, needs nothing.
  if (manifest === null || (!manifest.registered && manifest.sentAt === null)) {
    return pending.retired;
  }
  return Object.freeze([...pending.retired, manifest]);
}

/** Why a publication stopped and can go on unchanged later. */
export type RetryReason =
  /** No answer: the device is offline, or the answer was lost. */
  | "network"
  /** The hub or the provider asked to wait (`rate_limited`). */
  | "rate_limited"
  /** The hub or the provider is not ready (`unavailable`, `busy`, `hub_key_unusable`, 5xx). */
  | "unavailable"
  /** No answer from the person's own storage node: it, or this device, is offline. */
  | "node_off"
  /** Their node takes no more now (`rate_limited`): it is full, or has many uploads at once. */
  | "node_full"
  /** Their node answers and is not ready (`unavailable`, 5xx), or the upload to it broke off. */
  | "node_slow"
  /** An earlier upload under the same grant may still be running (binding section 5.5). */
  | "upload_running"
  /**
   * The hub still checks a video or a file of sound, or the photos on the
   * account's own node, which it fetches first (`scan_pending`). This is no
   * failure, and names nobody: the node or the hub may be the slow one.
   */
  | "scan_pending"
  /** An answer that should not come, such as an object missing again right after its upload. */
  | "unexpected"
  /**
   * A registration of a manifest this value gave up may still reach the
   * hub, and the hub would not refuse it now: wait until no copy can
   * arrive (`LATE_REQUEST_SECS`), then the manifest can be deleted for good.
   */
  | "in_flight";

/** A refusal that needs the person or the app to change something. */
export interface Refusal<
  C extends string =
    | UploadRefusalCode
    | PostProblemCode
    | CollaborationProblemCode
    | OrganisationProblemCode,
> {
  /**
   * The hub's or the provider's code: the media and posts codes of
   * `@whitespace/api-client`, those of its collaborations for a draft of a part and of its
   * organisations for a shared draft, the provider codes of storage HTTP binding
   * section 9, or a code of this module (`LocalCode`).
   */
  readonly code: C;
  /** The content ids at fault, from the problem's `objects` or the upload. */
  readonly objects: readonly string[];
  /** The block at fault, counted from 0, for a post refusal. */
  readonly block: number | null;
}

/** The codes that refuse a grant, an upload or a registration. */
export type UploadRefusalCode = MediaProblemCode | ProviderCode | LocalCode;

/** The codes of storage HTTP binding section 9 that end an upload with a refusal. */
export type ProviderCode = "delisted" | "account_not_served" | "too_large" | "unknown_media_type";

/**
 * Codes of this module.
 *
 * - `bytes_changed`: the bytes given for an original are not the ones the
 *   draft names.
 * - `bytes_altered`: the provider answered `size_mismatch` or
 *   `hash_mismatch` to `MAX_ALTERED` uploads of an original whose bytes
 *   matched here: something between the device and the provider changes
 *   them, such as a proxy.
 * - `file_unreadable`: a clean copy on this device is gone, or is not what
 *   was written any more.
 * - `upload_without_parts`: the provider takes a video or a file of sound
 *   only in one request, and this device can read it only part by part.
 * - `upload_too_slow`: the time of a grant, up to 65 minutes, passed before
 *   a video or a file of sound was at the provider. Another try takes as long.
 * - `unsafe_address`: a provider address this module does not send to
 *   (`isSafeAddress`).
 * - `device_not_accepted`: the hub no longer accepts this device's key, for
 *   the request or for what it signed (`wrong_signer`): it was signed out or
 *   revoked. Only signing in again helps.
 * - `voice_key_ended`: this device holds no key with which the hub takes a post
 *   of the organisation. An owner or admin can let the device in again.
 * - `device_clock`: the device clock and the hub's disagree: the hub found a
 *   request or a signed time outside its window (`expired`,
 *   `not_yet_valid`), or a grant the hub gave in this run had expired by the
 *   device clock already.
 * - `account_suspended`: a moderator suspended the account for a time.
 * - `account_closed`: a moderator closed the account.
 * - `device_paused`: another device of the account blocked this one.
 * - `unexpected`: an answer no rule of the binding or the API gives.
 */
export type LocalCode =
  | "bytes_changed"
  | "bytes_altered"
  | "file_unreadable"
  | "upload_without_parts"
  | "upload_too_slow"
  | "unsafe_address"
  | "device_not_accepted"
  | "voice_key_ended"
  | "device_clock"
  | typeof ACCOUNT_SUSPENDED
  | typeof ACCOUNT_CLOSED
  | typeof DEVICE_PAUSED
  | "unexpected";

/** Why a step ended the run of a post or of a story, see `PublishResult`. */
export type Halt<C extends string = Refusal["code"]> =
  | { readonly kind: "retry"; readonly reason: RetryReason; readonly after: number | null }
  | { readonly kind: "refused"; readonly refusal: Refusal<C> }
  | { readonly kind: "aborted" };

export type PublishResult =
  /** The hub published the post. `publication` is the record it signed. */
  | {
      readonly kind: "published";
      readonly pending: PendingPost;
      readonly postId: string;
      readonly publication: Uint8Array;
    }
  /** The hub keeps the post as a draft of its part, for the other side to answer. */
  | { readonly kind: "submitted"; readonly pending: PendingPost; readonly postId: string }
  /** The hub keeps the shared draft in this version, with its files in the upload list `list`. */
  | {
      readonly kind: "saved";
      readonly pending: PendingPost;
      readonly version: number;
      readonly list: string | null;
    }
  /**
   * Nothing to change: run `publishPost` again with `pending`, not before
   * `after` seconds if that is set, or once the device is online.
   */
  | {
      readonly kind: "retry";
      readonly pending: PendingPost;
      readonly reason: RetryReason;
      readonly after: number | null;
    }
  /**
   * The person or the app must change something, see `Refusal`. If
   * `pending.post` is still set, the hub may hold the post: `revisePost`
   * refuses, and `abandonPost` asks the hub before it gives anything up.
   */
  | { readonly kind: "refused"; readonly pending: PendingPost; readonly refusal: Refusal }
  /** The signal aborted the run. `pending` is where it stopped. */
  | { readonly kind: "aborted"; readonly pending: PendingPost }
  /**
   * The store holds a newer value than this run's: another run or an
   * abandon took the pending post. This run sent nothing after it learned
   * that. Read the store for the current value.
   */
  | { readonly kind: "superseded" }
  /**
   * The pending post was abandoned: `abandonPost` took it, or the hub
   * deleted its manifest (`manifest_deleted`). Nothing new was signed.
   */
  | { readonly kind: "abandoned" };

/** How far a run got, for the composer. */
export interface PublishProgress {
  readonly stage: "uploading" | "registering" | "publishing";
  /** Originals the provider holds. */
  readonly held: number;
  readonly total: number;
  /** Bytes the provider has, of `totalBytes`, those of an upload in parts included. */
  readonly heldBytes: number;
  readonly totalBytes: number;
}

/** The progress of `all`, whose uploads stand as `uploads` says. */
export function progressOf(
  stage: PublishProgress["stage"],
  all: readonly Original[],
  uploads: Readonly<Record<string, UploadState>>,
): PublishProgress {
  const held = all.filter(({ contentId }) => uploads[contentId]?.step === "held");
  const arrived = all.map(({ contentId, size }) => {
    const state = uploads[contentId];
    return state?.step === "held" ? size : state?.step === "granted" ? (state.reached ?? 0) : 0;
  });
  return {
    stage,
    held: held.length,
    total: all.length,
    heldBytes: arrived.reduce((sum, bytes) => sum + bytes, 0),
    totalBytes: all.reduce((sum, { size }) => sum + size, 0),
  };
}

/**
 * Keeps a new value of a pending post, if the store still holds the value
 * it was made from: the one whose `revision` is one less. It answers true
 * if it stored `pending`, false if the store holds another value (a newer
 * one, or none because the draft was deleted). The check and the write are
 * one step, so of two calls with the same revision at most one answers
 * true. If it throws, the run stops and the error propagates.
 */
export type SavePending = (pending: PendingPost) => Promise<boolean>;

/**
 * A store of one pending post in memory, with the compare and set that
 * `SavePending` asks for: `save` checks the revision and writes with no
 * `await` between them, so of two calls in one JavaScript realm (one tab)
 * at most one with a given revision answers true. It is the store the app
 * needs while its drafts live in memory per tab.
 *
 * A store shared between tabs, or kept on disk, must make the compare and
 * the write one transaction of that storage, such as one IndexedDB
 * `readwrite` transaction, which the browser runs alone against every
 * other tab, and must keep the value as the plain JSON it is. A test that
 * any store meets this contract is not here yet.
 */
export class MemoryPendingStore {
  #value: PendingPost | null = null;

  /** The value the store holds, or null once cleared or before the first `put`. */
  get value(): PendingPost | null {
    return this.#value;
  }

  /**
   * Holds `pending` in place of any value, as for a new draft from
   * `preparePost`, and returns it. A changed draft from `revisePost` goes
   * through `save` instead, so it does not overwrite a run's newer value.
   */
  put(pending: PendingPost): PendingPost {
    this.#value = pending;
    return pending;
  }

  /** Drops the value, as when the person deletes the draft: every later `save` answers false. */
  clear(): void {
    this.#value = null;
  }

  readonly save: SavePending = async (next) => {
    const held = this.#value;
    if (held === null || next.revision !== held.revision + 1) return false;
    this.#value = next;
    return true;
  };
}

/** What signs for an organisation, for one post or manifest. */
export interface Voice {
  /** A session of its voice key. Who gets it disposes of it. */
  readonly session: Session;
  /** The hub's time, rounded down to the minute, so that the signed time does not show whose clock it was. */
  readonly createdAt: UnixSeconds;
}

export interface PublishOptions {
  readonly crypto: WhitespaceCrypto;
  /** The session of the account that publishes. It signs the manifest and the post. */
  readonly session: Session;
  /** A client of the hub that signs with `session`. */
  readonly client: ApiClient;
  /**
   * The voice of an organisation as the hub shares it with this device now
   * (`OrganisationKeys.voice`), or null if it shares none. It signs a post by
   * an organisation in the place of `session`, which still signs the requests.
   * Without it, such a post is refused with `voice_key_ended`.
   */
  readonly voice?: (organisation: string) => Promise<Voice | null>;
  /** The `fetch` for the provider. Defaults to `globalThis.fetch`. */
  readonly fetch?: FetchFunction;
  /**
   * The device clock, the one the client's signer reads: `sentAt` comes
   * from it, and the abandon of a post or a registration relies on the
   * signed time being at most 10 seconds after it. Also for grant expiry.
   */
  readonly clock: Clock;
  /** The value as the store holds it now. */
  readonly pending: PendingPost;
  /**
   * The bytes of the original with this content id. A clean copy goes to the
   * provider from the `Blob` it is, or on a phone part by part from the
   * `FileInParts`, never whole in memory, so nothing here hashes it again:
   * its content id was made as it was written, and the provider checks what
   * arrives.
   */
  readonly bytes: (
    contentId: string,
  ) => Promise<Uint8Array | Pick<Blob, "arrayBuffer"> | FileInParts>;
  /**
   * Whether the caller has the picture of this original in another file too,
   * as a JPEG beside an AVIF. If the hub could not read it, the run then ends
   * with `refused`, `scan_failed`, so that the other one can go out at once.
   * Else it ends with `retry`, as after every failure of the hub.
   */
  readonly hasOther?: (contentId: string) => boolean;
  /**
   * Keeps each new value. The run calls it before its first request, to
   * take the value, and before every request that a new value describes,
   * so a run that stops anywhere, also by a crash, finds the signed
   * manifest and post it may have sent. Once it answers false the run
   * sends nothing more and ends with `superseded`.
   */
  readonly save: SavePending;
  readonly signal?: AbortSignal;
  readonly onProgress?: (progress: PublishProgress) => void;
}

/** Ends a run with `result`. */
class Stop {
  readonly result: PublishResult;

  constructor(result: PublishResult) {
    this.result = result;
  }
}

/**
 * What an answer to `PUT /posts/{post_id}` proves about every copy of the
 * post sent so far:
 *
 * - `published`: the hub published the post. `post_deleted` counts: the
 *   post was published and deleted since, and its id never publishes again.
 * - `not_published`: the hub holds no copy and will take none, so the post
 *   may be cleared and signed anew.
 * - `unknown`: the hub may hold a copy. The post is kept.
 *
 * A refusal of the first copy of a post proves that the hub holds none, as
 * no other copy was sent. For a later copy it depends on the code, by the
 * order of the hub's checks (posts module README, "Publishing"): a check
 * that refuses every copy of these bytes the same way, or that comes after
 * step 6 (a published post gets 200 there), proves it; a check that depends
 * on what changed since the first copy (a key revoked or signed out, a
 * manifest deleted, an expiry passed) does not.
 */
type PostStanding = "published" | "not_published" | "unknown";

/** `PostStanding` of a refusal of a later copy, for each code of the posts module. */
const postAnswers: Readonly<Record<PostProblemCode, PostStanding>> = Object.freeze({
  // Steps 1 to 3 and the parts of step 5 that read only the bytes: every
  // copy gets the same answer.
  malformed: "not_published",
  over_limit: "not_published",
  unknown_version: "not_published",
  unknown_critical_extension: "not_published",
  unsupported_algorithm: "not_published",
  wrong_structure_type: "not_published",
  post_id_mismatch: "not_published",
  bad_signature: "not_published",
  expiring_manifest: "not_published",
  unknown_source: "not_published",
  media_mismatch: "not_published",
  // The hub clock never goes back, so a created at too far ahead now was
  // too far ahead for every earlier copy.
  not_yet_valid: "not_published",
  // Steps 4 and 5, on records that change: a key revoked or signed
  // out after the first copy, a manifest deleted after the post was, the
  // role in an organisation or its page.
  wrong_signer: "unknown",
  wrong_account: "unknown",
  page_not_public: "unknown",
  page_not_found: "unknown",
  manifest_mismatch: "unknown",
  expired: "unknown",
  // The other side of a collaboration may approve the draft meanwhile.
  draft_not_approved: "unknown",
  project_opens_later: "unknown",
  // Step 6.
  post_deleted: "published",
  // Step 7 comes after step 6, where a published post gets 200.
  unsupported_block: "not_published",
  invalid_characters: "not_published",
  not_normalized: "not_published",
  invalid_format: "not_published",
  cluster_too_long: "not_published",
  too_long: "not_published",
  unused_media: "not_published",
  too_many_highlights: "not_published",
  // Nor does a project that went public close again.
  project_public: "not_published",
  missing_partnership_label: "not_published",
  partnership_not_running: "not_published",
  // Also after step 6. The version of a shared draft only goes up, and one that
  // ended does not come back.
  shared_draft_changed: "not_published",
  shared_draft_gone: "not_published",
  aspect_mismatch: "not_published",
  media_not_scanned: "not_published",
  media_refused: "not_published",
  duration_mismatch: "not_published",
  unsupported_ratio: "not_published",
  poster_missing: "not_published",
  // The route does not answer these. Should one come, it proves nothing.
  post_not_found: "unknown",
  topic_removed: "unknown",
  area_removed: "unknown",
  collection_not_found: "unknown",
  collection_changed: "unknown",
  collection_ended: "unknown",
  too_many_collections: "unknown",
  post_unfit: "unknown",
  same_account: "unknown",
  invalid_end: "unknown",
  invalid_words: "unknown",
  invalid_cursor: "unknown",
  invalid_limit: "unknown",
  account_deleted: "unknown",
});

/**
 * What `error`, the answer to a `PUT /posts/{post_id}` or to a submitted
 * draft, proves about the post, `first` if no earlier copy of it was sent.
 */
function postStanding(error: ApiError, first: boolean, isDraft: boolean): PostStanding {
  switch (error.kind) {
    case "signature":
    case "request":
      // Nothing was sent.
      return first ? "not_published" : "unknown";
    case "network":
    case "response":
    case "redirect":
      return "unknown";
    case "problem": {
      // A server failure may come after the commit; a wait comes before
      // anything was checked.
      if (error.status >= 500 || error.status === 429) return "unknown";
      // Nobody published a draft, so another one may be signed in its place.
      if (isDraft) return "not_published";
      const code = knownCode(error, postProblemCodes);
      if (code === "post_deleted") return "published";
      if (first) return "not_published";
      // The body limit reads only the bytes. A refused request signature
      // (401) comes before every check.
      if (error.status === 413) return "not_published";
      if (error.status === 401 || code === null) return "unknown";
      return postAnswers[code];
    }
  }
}

/**
 * A file that is read part by part, since it does not fit in memory: a
 * `Blob`, or a clean copy on a phone. A read that fails, or that would give
 * other bytes than were written, rejects.
 */
export type FileInParts = Pick<Blob, "size" | "arrayBuffer"> & {
  slice(start: number, end: number): Pick<Blob, "arrayBuffer">;
};

/** The request settings of every request to a provider (binding sections 3.4, 5.2, 8.1). */
export const providerRequest = {
  credentials: "omit",
  referrerPolicy: "no-referrer",
  redirect: "error",
  cache: "no-store",
  mode: "cors",
} as const satisfies RequestInit;

/**
 * Whether this module sends to `address`: `https:`, or `http:` on the
 * loopback interface only, so that a grant, an unpublished content id or
 * what a viewer looks at never crosses a network in clear text.
 */
export function isSafeAddress(address: string): boolean {
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    return false;
  }
  if (url.username !== "" || url.password !== "") return false;
  if (url.protocol === "https:") return true;
  return (
    url.protocol === "http:" &&
    (url.hostname === "127.0.0.1" || url.hostname === "[::1]" || url.hostname === "localhost")
  );
}

/**
 * The hub's time in whole seconds from the `Date` of an answer, or null
 * if it carries none in the form HTTP sends (RFC 9110 section 5.6.7).
 */
export function hubTime(headers: Headers): number | null {
  const value = headers.get("date");
  if (
    value === null ||
    !/^[A-Z][a-z]{2}, \d{2} [A-Z][a-z]{2} \d{4} \d{2}:\d{2}:\d{2} GMT$/.test(value)
  ) {
    return null;
  }
  const millis = Date.parse(value);
  return Number.isFinite(millis) ? Math.floor(millis / 1000) : null;
}

/** Seconds from `Retry-After`, bounded, or `DEFAULT_WAIT`. */
export function retryAfter(headers: Headers | null): number {
  const value = headers?.get("retry-after");
  const seconds =
    value !== null && value !== undefined && /^\d+$/.test(value) ? Number(value) : NaN;
  return Number.isFinite(seconds) ? Math.min(Math.max(seconds, 1), MAX_WAIT) : DEFAULT_WAIT;
}

/** The bytes of an upload in parts that the provider says it has (binding section 5.8), or null. */
function offsetOf(response: Response): number | null {
  const value = response.headers.get(UPLOAD_OFFSET) ?? "";
  const offset = Number(value);
  return /^[0-9]+$/.test(value) && Number.isSafeInteger(offset) ? offset : null;
}

/** A provider's problem code, read from at most 4 KiB of the body (binding section 8.6). */
async function providerCode(response: Response): Promise<string | null> {
  try {
    const reader = response.body?.getReader();
    if (reader === undefined) return null;
    const chunks: Uint8Array[] = [];
    let length = 0;
    while (length <= 4096) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      length += value.length;
    }
    await reader.cancel().catch(() => undefined);
    if (length > 4096) return null;
    const text = new TextDecoder().decode(concat(chunks, length));
    const body: unknown = JSON.parse(text);
    const code =
      typeof body === "object" && body !== null && "code" in body ? body.code : undefined;
    return typeof code === "string" && /^[a-z][a-z0-9_]{0,31}$/.test(code) ? code : null;
  } catch {
    return null;
  }
}

function concat(chunks: readonly Uint8Array[], length: number): Uint8Array {
  const out = new Uint8Array(length);
  let at = 0;
  for (const chunk of chunks) {
    out.set(chunk, at);
    at += chunk.length;
  }
  return out;
}

/**
 * Reads the device clock and stores the reading with `store`, before a
 * request that `sentAt` describes. The signer reads the clock again when
 * the request goes, right after this answers, so this stores again until a
 * save answers within `SIGNED_WITHIN - 1` seconds of its reading: the
 * signed time is then at most `SIGNED_WITHIN` seconds after `sentAt`.
 * `taken` if the store holds another value, `slow` if three saves in a row
 * were slower.
 */
async function stamp(
  clock: Clock,
  store: (sentAt: number) => Promise<boolean>,
): Promise<"stored" | "taken" | "slow"> {
  for (let tries = 0; tries < 3; tries += 1) {
    const sentAt = clock();
    if (!(await store(sentAt))) return "taken";
    if (clock() < sentAt + SIGNED_WITHIN) return "stored";
  }
  return "slow";
}

/**
 * Whether an answer came from the hub's handler or before it: no copy of that
 * request is left. `scan_failed` is a 503 of the handler, which kept nothing.
 */
function answered(error: ApiError): boolean {
  return error instanceof ApiProblem && (error.status < 500 || error.is("scan_failed"));
}

/**
 * The refusal of a registration with a file that the hub could not read and
 * that the caller has another one for (`PublishOptions.hasOther`), or `null`.
 * The hub gave no verdict (`scan_failed`), so without another file the same one
 * is worth a second try.
 */
export function unreadWithOther(
  error: ApiError,
  hasOther: PublishOptions["hasOther"],
): Halt<MediaProblemCode> | null {
  if (hasOther === undefined || !(error instanceof ApiProblem)) return null;
  const named = error.is("scan_failed") ? (error.read().objects ?? []) : [];
  return named.some(hasOther) ? refused("scan_failed", named) : null;
}

/**
 * Whether the hub refused a registration in a way it refuses every copy
 * of the same envelope, now and later, while the hub runs the same scanner
 * version and body limit: its checks of the bytes (400, 413, and the
 * signature, key and account of the manifest, 403), its scan, whose
 * verdict it keeps for the content id and scanner version, a time already
 * past (the hub clock never goes back), or an account it deleted (410).
 * Media module README, "Registering a manifest".
 */
function neverRegisters(error: ApiProblem): boolean {
  if ([400, 403, 410, 413].includes(error.status)) return true;
  if (error.status !== 422) return false;
  const code = knownCode(error, mediaProblemCodes);
  return (
    code === "expired" ||
    code === "media_type_not_supported" ||
    (code?.startsWith("image_") ?? false) ||
    (code?.startsWith("video_") ?? false)
  );
}

/** The query with which a request acts for an organisation in the place of the caller. */
export const actingFor = (organisation: string | null | undefined) =>
  organisation == null ? {} : { organisation };

/** Sends the registration of a signed manifest. A repeat gets the first receipt. */
export function registerManifest(
  client: ApiClient,
  manifest: {
    readonly id: string;
    readonly envelope: string;
    readonly organisation?: string | null;
  },
  signal: AbortSignal | undefined,
) {
  return client.put("/media/manifests/{manifest_id}", {
    path: { manifest_id: manifest.id },
    query: actingFor(manifest.organisation),
    body: { manifest: manifest.envelope },
    ...(signal !== undefined && { signal }),
  });
}

/**
 * The originals to upload again under new grants before the same manifest
 * is registered again, because the provider lost them or never got them:
 * empty for every other refusal of a registration.
 */
export function lostOriginals(error: ApiError): readonly string[] {
  return error instanceof ApiProblem &&
    (error.is("objects_missing") || error.is("size_mismatch") || error.is("hash_mismatch"))
    ? (error.read().objects ?? [])
    : [];
}

/** What giving up one manifest came to. */
type GivenUp =
  /** The hub holds no live copy, and a late copy of a registration is refused. */
  | { readonly kind: "gone" }
  /** A post the hub published names it, so it stays. */
  | { readonly kind: "in_use" }
  /** A registration may still arrive, and the hub would take it now: try again in `after` seconds. */
  | { readonly kind: "wait"; readonly after: number }
  /** A request failed, see `error`. */
  | { readonly kind: "failed"; readonly error: ApiError }
  /** The store was too slow to bound a request's signed time (`stamp`): nothing was sent. */
  | { readonly kind: "slow" }
  /** The store holds another value. */
  | { readonly kind: "superseded" };

interface GiveUpOptions {
  readonly client: ApiClient;
  readonly clock: Clock;
  readonly signal: AbortSignal | undefined;
  /** Stores `manifest` in place of the retired manifest with its id: false if the store took another value. */
  readonly update: (manifest: PendingManifest) => Promise<boolean>;
}

/**
 * Gives up one retired manifest, so that the hub keeps no live copy and
 * no copy still in flight registers it later.
 *
 * A deletion of an id the hub never registered answers
 * `manifest_not_found` and leaves no record, so it proves nothing while a
 * registration may be in flight. Such a manifest is first registered here,
 * with the same envelope, and then deleted: the hub keeps the deleted id,
 * and answers every later copy with `manifest_deleted`. Once no copy can
 * arrive (`LATE_REQUEST_SECS` after `sentAt`) the deletion alone settles
 * it, and a manifest never sent needs nothing.
 */
async function giveUp(options: GiveUpOptions, given: PendingManifest): Promise<GivenUp> {
  const { client, clock, signal } = options;
  let manifest = given;
  const store = async (next: PendingManifest) => {
    if (!(await options.update(next))) return false;
    manifest = next;
    return true;
  };
  if (
    !manifest.registered &&
    manifest.sentAt !== null &&
    clock() < manifest.sentAt + LATE_REQUEST_SECS
  ) {
    const before = manifest.sentAt;
    const stamped = await stamp(clock, (sentAt) => store({ ...manifest, sentAt }));
    if (stamped === "taken") return { kind: "superseded" };
    if (stamped === "slow") return { kind: "slow" };
    const answer = await registerManifest(client, manifest, signal);
    if (answer.ok) {
      if (!(await store({ ...manifest, registered: true, sentAt: null }))) {
        return { kind: "superseded" };
      }
    } else {
      const error = answer.error;
      // This copy is settled: only the earlier ones may still arrive.
      if (answered(error) && !(await store({ ...manifest, sentAt: before }))) {
        return { kind: "superseded" };
      }
      if (!(error instanceof ApiProblem)) return { kind: "failed", error };
      if (error.is("manifest_deleted") || neverRegisters(error) || isRoleGone(error)) {
        return { kind: "gone" };
      }
      // The hub kept nothing of this copy. Should it take a late one, no post
      // names that manifest, and the hub deletes it after seven days. Waiting
      // for that copy would hold up the post with the JPEG.
      if (error.is("scan_failed")) return { kind: "gone" };
      if (error.status === 401 || error.status === 429 || error.status >= 500) {
        return { kind: "failed", error };
      }
      // `objects_missing`, `storage_full`, `size_mismatch`, `hash_mismatch`,
      // `not_yet_valid` and codes this client does not know: the hub may
      // take a later copy.
      return { kind: "wait", after: Math.max(1, before + LATE_REQUEST_SECS - clock()) };
    }
  }
  if (!manifest.registered && manifest.sentAt === null) return { kind: "gone" };
  const answer = await client.delete("/media/manifests/{manifest_id}", {
    path: { manifest_id: manifest.id },
    query: actingFor(manifest.organisation),
    ...(signal !== undefined && { signal }),
  });
  if (answer.ok) return { kind: "gone" };
  const error = answer.error;
  if (error instanceof ApiProblem && error.is("manifest_in_use")) return { kind: "in_use" };
  // Registered and then not found: the account's rows were erased. Not
  // registered: no copy can arrive any more.
  if (error instanceof ApiProblem && error.is("manifest_not_found")) return { kind: "gone" };
  if (isRoleGone(error)) return { kind: "gone" };
  return { kind: "failed", error };
}

/**
 * Whether the caller may no longer act for the organisation. What they left
 * there is its own, and only whoever may still act for it can take it back.
 */
const isRoleGone = (error: ApiError) =>
  error instanceof ApiProblem && error.status === 404 && error.is("organisation_not_found");

/** `list` with `manifest` in place of the entry with its id. */
function replaced(
  list: readonly PendingManifest[],
  manifest: PendingManifest,
): readonly PendingManifest[] {
  return Object.freeze(
    list.map((other) => (other.id === manifest.id ? Object.freeze(manifest) : other)),
  );
}

/** The halt that asks to run again, not before `after` seconds if that is set. */
function retry(reason: RetryReason, after: number | null = null): Halt<never> {
  return { kind: "retry", reason, after };
}

const NODE_REASONS: Partial<Record<RetryReason, RetryReason>> = {
  network: "node_off",
  rate_limited: "node_full",
  unavailable: "node_slow",
};

/** `halt`, for which the person's own node is the cause, with the reason that names it. */
function byOwnNode<C extends string>(halt: Halt<C>): Halt<C> {
  if (halt.kind !== "retry") return halt;
  return retry(NODE_REASONS[halt.reason] ?? halt.reason, halt.after);
}

export function refused<C extends string>(
  code: C,
  objects: readonly string[] = [],
  block: number | null = null,
): Halt<C> {
  return { kind: "refused", refusal: { code, objects: Object.freeze([...objects]), block } };
}

/**
 * What a hub call that failed with `error` means for a run. `codes` are the
 * codes of the called route's module beside those of the media module.
 */
export function hubHalt<C extends string>(
  error: ApiError,
  codes: readonly C[],
): Halt<C | MediaProblemCode | LocalCode> {
  switch (error.kind) {
    case "network":
      return error.aborted ? { kind: "aborted" } : retry("network");
    case "problem": {
      const data = error.read();
      if (error.is("rate_limited")) return retry("rate_limited", retryAfter(data.headers));
      if (error.is("scan_pending")) return retry("scan_pending", retryAfter(data.headers));
      if (
        error.status >= 500 ||
        error.is("unavailable") ||
        error.is("busy") ||
        error.is("hub_key_unusable")
      ) {
        return retry("unavailable", retryAfter(data.headers));
      }
      // The request's key (401) or the key that signed the manifest or
      // the post (403): both are this device's.
      if (error.is("wrong_signer") && (error.status === 401 || error.status === 403)) {
        return refused("device_not_accepted");
      }
      // A request time (401) or a signed created at (422) outside the
      // hub's window of 300 seconds.
      if (
        (error.status === 401 && (error.is("expired") || error.is("not_yet_valid"))) ||
        (error.status === 422 && error.is("not_yet_valid"))
      ) {
        return refused("device_clock");
      }
      if (error.is(ACCOUNT_SUSPENDED)) return refused(ACCOUNT_SUSPENDED);
      if (error.is(ACCOUNT_CLOSED)) return refused(ACCOUNT_CLOSED);
      if (error.is(DEVICE_PAUSED)) return refused(DEVICE_PAUSED);
      if (isRoleGone(error)) return refused("wrong_account");
      const code = knownCode(error, mediaProblemCodes) ?? knownCode(error, codes) ?? "unexpected";
      return refused(code, data.objects ?? [], data.block);
    }
    case "response":
      if (error.status >= 500) return retry("unavailable", DEFAULT_WAIT);
      return refused("unexpected");
    case "redirect":
    case "signature":
    case "request":
      return refused("unexpected");
  }
}

/**
 * Gives up what a provider holds of the unfinished upload of `contentId`
 * (binding section 5.8), so that it frees the bytes at once. Without this
 * request, or if it fails, they go ten minutes after the last one arrived.
 */
export async function dropUpload(
  send: FetchFunction,
  { uploads, provider }: Pick<PendingPost, "uploads" | "provider">,
  contentId: string,
): Promise<void> {
  const state = uploads[contentId];
  if (state?.step !== "granted" || !state.sent || state.parts !== true) return;
  const url = `${state.via ?? provider?.baseUrl ?? ""}/v1/uploads`;
  const headers = { [GRANT]: state.grant };
  await send(url, { ...providerRequest, method: "DELETE", headers }).catch(() => undefined);
}

/**
 * One original to upload. The caller owns `state` and `provider` and keeps
 * each new value; a callback that throws ends the run with its error.
 */
export interface OriginalUploadOptions
  extends Pick<PublishOptions, "crypto" | "client" | "fetch" | "clock" | "bytes" | "signal"> {
  /** The content id, 66 lowercase hex digits. */
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: string;
  /** The organisation for which it is uploaded, or null for the person. */
  readonly organisation?: string | null;
  readonly state: () => UploadState;
  /** Called before every request that the new state describes. */
  readonly setState: (state: UploadState) => Promise<void>;
  readonly provider: () => GrantProvider | null;
  /** Called with the provider of each new grant, before `setState`. */
  readonly setProvider: (provider: GrantProvider) => Promise<void>;
  readonly onProgress?: () => void;
  /**
   * The conversation that a sealed photo is for, or `null` for a part of a
   * backup. Its grant is one of an attachment.
   */
  readonly conversation?: string | null;
}

/**
 * The upload of one original within one run, for a post, a story and a private message:
 * the one place that asks for a grant, sends bytes to the provider and
 * decides what each answer means. Keep it for the whole run: it bounds the
 * grants the run asks for.
 */
export class OriginalUpload {
  readonly #o: OriginalUploadOptions;
  readonly #fetch: FetchFunction;
  /** The grants the hub gave this run. */
  #grants = 0;

  constructor(options: OriginalUploadOptions) {
    this.#o = options;
    this.#fetch = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
  }

  /** Brings the original to `held`, which answers null, or says why not. */
  async run(): Promise<Halt<UploadRefusalCode> | null> {
    const id = this.#o.contentId;
    for (;;) {
      if (this.#o.signal?.aborted === true) return { kind: "aborted" };
      const state = this.#o.state();
      if (state.step === "held") return null;
      let halt: Halt<UploadRefusalCode> | null = null;
      if (state.step === "needs_grant") {
        halt = await this.#grant(state.altered);
      } else if (state.expiresAt > this.#o.clock()) {
        const own = this.#own;
        const sent = await this.#send(state);
        halt = sent && (own ? byOwnNode(sent) : sent);
      } else if (this.#grants > 0) {
        // The grant's expiry is by the hub clock. A grant this run just got
        // that looks expired means the device clock runs ahead of the hub's
        // by more than the grant's lifetime: a new grant would look the same.
        return refused("device_clock", [id]);
      } else {
        // The provider refuses an upload under an expired grant; a new one
        // costs one round trip to the hub (binding section 5.5).
        await this.#restart(state);
      }
      if (halt !== null) return halt;
    }
  }

  /** Begins again under a new grant: nothing that arrived counts any more. */
  async #restart({ altered }: Granted): Promise<void> {
    await this.#o.setState({ step: "needs_grant", altered });
    this.#o.onProgress?.();
  }

  async #grant(altered: number): Promise<Halt<UploadRefusalCode> | null> {
    const { contentId: id, size, mediaType, organisation, conversation, signal } = this.#o;
    // One grant per original and run, and one more to replace a grant that
    // the provider refused or that expired (binding section 5.5, step 4).
    if (this.#grants === 2) return refused("unexpected", [id]);
    const code = this.#o.crypto.mediaTypeCode(mediaType);
    if (code === null) return refused("unknown_media_type", [id]);
    const { client } = this.#o;
    const aborts = signal !== undefined && { signal };
    const answer =
      conversation === undefined
        ? await client.post("/media/grants", {
            query: actingFor(organisation),
            body: { content_id: id, size, media_type: code, role: ORIGINAL },
            ...aborts,
          })
        : await client.post("/media/attachments", {
            body: { ...(conversation && { group_id: conversation }), content_id: id, size },
            ...aborts,
          });
    if (!answer.ok) {
      // The queue says next that the conversation is over for this device.
      const over = answer.error instanceof ApiProblem && answer.error.is("not_a_member");
      return over ? retry("unexpected") : hubHalt(answer.error, mediaProblemCodes);
    }
    this.#grants += 1;
    const grant = answer.data;
    if (!isSafeAddress(grant.base_url)) return refused("unsafe_address");
    const relayed = grant.location_id !== grant.provider_id;
    const known = this.#o.provider();
    // The grant of a relayed file does not say where the node is.
    if (!relayed || known?.id !== grant.location_id) {
      await this.#o.setProvider(
        Object.freeze({
          id: grant.location_id,
          baseUrl: relayed ? "" : grant.base_url,
          ...((relayed || grant.own_node) && { own: true }),
        }),
      );
    }
    await this.#o.setState({
      step: "granted",
      ...(relayed && { via: grant.base_url }),
      grant: grant.grant,
      grantId: grant.grant_id,
      expiresAt: grant.expires_at,
      sent: false,
      rounds: 0,
      altered,
      ...(grant.parts && { parts: true }),
    });
    return null;
  }

  /** Where the upload goes if not to the provider. */
  get #via(): string | undefined {
    const state = this.#o.state();
    return state.step === "granted" ? state.via : undefined;
  }

  /** Whether the upload goes to the person's own storage node. */
  get #own(): boolean {
    return this.#via === undefined && this.#o.provider()?.own === true;
  }

  /** A provider request. A rejected `fetch` is `retry`, `network`, or `aborted` by the signal. */
  async #provider(path: string, init: RequestInit): Promise<Response | Halt<never>> {
    const signal = this.#o.signal;
    if (signal?.aborted === true) return { kind: "aborted" };
    try {
      return await this.#fetch(`${this.#via ?? this.#o.provider()?.baseUrl ?? ""}${path}`, {
        ...providerRequest,
        ...init,
        ...(signal !== undefined && { signal }),
      });
    } catch {
      return this.#o.signal?.aborted === true ? { kind: "aborted" } : retry("network");
    }
  }

  /**
   * Asks whether the provider serves the object, and stores `held` if it
   * does: `held`, `missing`, or the halt for no usable answer. A wait it
   * asks for (429, 503) ends the run with its `Retry-After`, as for every
   * other request.
   */
  async #ask(): Promise<"held" | "missing" | Halt<never>> {
    const response = await this.#provider(`/v1/objects/${this.#o.contentId}`, { method: "HEAD" });
    if ("kind" in response) return response;
    if (response.status === 200) {
      await this.#o.setState({ step: "held" });
      return "held";
    }
    if (response.status === 404) return "missing";
    return this.#unusable(response);
  }

  /** The halt for an answer to `HEAD` that says nothing of the object or the upload. */
  #unusable(response: Response): Halt<never> {
    if (response.status === 429) return retry("rate_limited", retryAfter(response.headers));
    // The answer has no code. A provider names a wait with each 503, and a
    // proxy before a node that is off does not. A 500 is the node's own.
    const off = this.#own && !response.headers.has("Retry-After");
    if (response.status === 503 && !off) return retry("unavailable", retryAfter(response.headers));
    return retry(this.#own && response.status === 500 ? "unavailable" : "network");
  }

  /**
   * Asks how many bytes of the upload in parts the provider has. That ends
   * the request that sent them, if it still seems to run. 0 if the provider
   * has none, takes no parts any more, or names as many as the whole has: a
   * whole object is no unfinished upload.
   */
  async #askParts(grant: string): Promise<number | Halt<never>> {
    const headers = { [GRANT]: grant };
    const response = await this.#provider("/v1/uploads", { method: "HEAD", headers });
    if ("kind" in response) return response;
    if (response.status === 429 || response.status >= 500) return this.#unusable(response);
    const reached = offsetOf(response) ?? 0;
    return reached < this.#o.size ? reached : 0;
  }

  /**
   * Sends the rest of `body` in parts, by binding section 5.8. It gives the
   * first answer after which no more bytes arrive, the last one included, and
   * the state then. After a cut it goes on at once, as long as bytes arrive.
   */
  async #sendParts(
    given: Granted,
    body: FileInParts | Uint8Array<ArrayBuffer>,
  ): Promise<{
    readonly response: Response | Halt<UploadRefusalCode>;
    readonly state: Granted;
  }> {
    const { contentId: id, size, onProgress } = this.#o;
    let state = given;
    for (;;) {
      const from = state.reached ?? 0;
      const to = Math.min(from + PART_BYTES, size);
      const rest = body.slice(from, to);
      const part =
        rest instanceof Blob || rest instanceof Uint8Array
          ? rest
          : await rest.arrayBuffer().then(
              (bytes) => new Uint8Array(bytes),
              () => null,
            );
      if (part === null) return { response: refused("file_unreadable", [id]), state };
      const response = await this.#provider("/v1/uploads", {
        method: "POST",
        headers: { [GRANT]: state.grant, "Content-Type": OCTETS, [UPLOAD_OFFSET]: String(from) },
        body: part,
      });
      let reached: number | null;
      if ("kind" in response) {
        if (response.kind === "aborted") return { response, state };
        const asked = await this.#askParts(state.grant);
        if (typeof asked !== "number") return { response: asked, state };
        reached = asked;
      } else {
        reached = offsetOf(response);
      }
      if (reached === null || reached <= from || reached >= size) return { response, state };
      state = { ...state, reached };
      await this.#o.setState(state);
      onProgress?.();
    }
  }

  /** One upload attempt under `state`, by binding sections 5.4 and 5.5: null to go on from the new state. */
  async #send(given: Granted): Promise<Halt<UploadRefusalCode> | null> {
    const { contentId: id, size, mediaType, onProgress } = this.#o;
    const recording = mediaType === VIDEO || mediaType === SOUND;
    const parts = recording && given.parts === true;
    let state = given;
    if (state.sent) {
      const reached = parts ? await this.#askParts(state.grant) : 0;
      if (typeof reached !== "number") return reached;
      // An earlier attempt may have completed: ask before sending again.
      const asked = reached > 0 ? "missing" : await this.#ask();
      if (asked !== "missing") return asked === "held" ? null : asked;
      if (reached > 0) {
        state = { ...state, reached };
        await this.#o.setState(state);
      } else if (recording) {
        // It starts again from its first byte and may need all the time of a grant.
        await this.#restart(state);
        return null;
      }
    }
    const file = await this.#o.bytes(id);
    let body: FileInParts | Uint8Array<ArrayBuffer>;
    if (recording && "slice" in file && !(file instanceof Uint8Array)) {
      if (file.size !== size) return refused("bytes_changed", [id]);
      body = file;
    } else {
      // A copy of the original's bytes, checked against the draft.
      body = new Uint8Array(file instanceof Uint8Array ? file : await file.arrayBuffer());
      if (body.length !== size || this.#o.crypto.contentIdText(body) !== id) {
        return refused("bytes_changed", [id]);
      }
    }
    if (!state.sent) {
      state = { ...state, sent: true };
      await this.#o.setState(state);
    }
    onProgress?.();
    let response: Response | Halt<UploadRefusalCode>;
    if (parts) ({ response, state } = await this.#sendParts(state, body));
    else if (!(body instanceof Blob || body instanceof Uint8Array)) {
      return refused("upload_without_parts", [id]);
    } else {
      const headers = { [GRANT]: state.grant, "Content-Type": OCTETS };
      response = await this.#provider("/v1/uploads", { method: "POST", headers, body });
    }
    const late = recording && this.#o.clock() >= state.expiresAt;
    if ("kind" in response) {
      // The provider asked for a wait when asked how far the upload came.
      if (response.kind !== "retry" || response.reason !== "network") return response;
      // No answer. The provider may have stored the bytes: ask it.
      const asked = await this.#ask();
      if (asked === "held") return null;
      if (asked !== "missing") return asked;
      if (late) return refused("upload_too_slow", [id]);
      // Their own node just answered, so it is not off.
      return retry(this.#own ? "unavailable" : "network");
    }
    if (response.status === 204) {
      await this.#o.setState({ step: "held" });
      onProgress?.();
      return null;
    }
    const code = await providerCode(response);
    switch (code) {
      case "grant_in_use": {
        const asked = await this.#ask();
        if (asked !== "missing") return asked === "held" ? null : asked;
        const rounds = state.rounds + 1;
        if (rounds >= MAX_ROUNDS) break;
        await this.#o.setState({ ...state, sent: true, rounds });
        return retry("upload_running", DEFAULT_WAIT);
      }
      case "offset_mismatch": {
        // The next run asks where to go on. With nothing there, the upload
        // completed before, or the provider let go of it.
        if (offsetOf(response) !== 0) return retry("unexpected");
        const asked = await this.#ask();
        if (asked !== "missing") return asked === "held" ? null : asked;
        break;
      }
      case "rate_limited":
      case "unavailable": {
        // Binding section 10: a wait past the grant's expiry is disregarded.
        const left = Math.max(1, state.expiresAt - this.#o.clock());
        return retry(code, Math.min(retryAfter(response.headers), left));
      }
      case "reservation_lost":
      case "provider_failure":
      case "request_timeout":
        return retry("unavailable", DEFAULT_WAIT);
      case "size_mismatch":
      case "hash_mismatch": {
        // The bytes matched the content id here, so the way changed them.
        const altered = state.altered + 1;
        if (altered >= MAX_ALTERED) return refused("bytes_altered", [id]);
        await this.#o.setState({ ...state, sent: true, altered });
        return retry("unexpected");
      }
      case "account_not_served":
        // As the hub says it when its fetch or lease meets the same refusal.
        return refused(this.#own ? "node_refused" : code, [id]);
      case "delisted":
      case "too_large":
      case "unknown_media_type":
        return refused(code, [id]);
      default:
        // A proxy answers for a node that is off, with no code of the binding.
        if (response.status >= 500 && code === null && this.#own) {
          return retry("network");
        }
        // Expired, refused or unknown grants: binding section 5.5, step 4,
        // asks the hub for a new grant, which `#grant` bounds.
        if (response.status >= 500) return retry("unavailable", retryAfter(response.headers));
        if (late || (recording && code === "expired")) return refused("upload_too_slow", [id]);
    }
    await this.#restart(state);
    return null;
  }
}

/** Who signs in one run: the person's session, or the voice of the organisation the content is by. */
export class Author {
  readonly #o: Pick<PublishOptions, "session" | "clock" | "voice">;
  readonly #organisation: string | null;
  #voice: Voice | null = null;
  /** How many signatures of a voice key the hub refused. */
  #refusals = 0;

  constructor(
    options: Pick<PublishOptions, "session" | "clock" | "voice">,
    organisation: string | null,
  ) {
    this.#o = options;
    this.#organisation = organisation;
  }

  /** What signs now, and the time to sign, or why nothing can. */
  async signer(): Promise<Voice | Halt<UploadRefusalCode>> {
    if (this.#organisation === null) {
      return { session: this.#o.session, createdAt: this.#o.clock() };
    }
    if (this.#refusals > 1) return refused("voice_key_ended");
    if (this.#voice === null) {
      try {
        this.#voice = (await this.#o.voice?.(this.#organisation)) ?? null;
      } catch (error: unknown) {
        if (!isApiError(error)) throw error;
        return hubHalt(error, mediaProblemCodes);
      }
    }
    return this.#voice ?? refused("voice_key_ended");
  }

  /**
   * Whether `error` refuses the signature of a voice key. The next `signer`
   * then asks for the key that took its place, once in a run.
   */
  lostKey(error: ApiError): boolean {
    if (this.#organisation === null || !(error instanceof ApiProblem)) return false;
    if (error.status !== 403 || !error.is("wrong_signer")) return false;
    this.dispose();
    this.#refusals += 1;
    return true;
  }

  dispose(): void {
    this.#voice?.session.dispose();
    this.#voice = null;
  }
}

/** A run of `publishPost`, with the value it advances. */
class Run {
  pending: PendingPost;
  readonly #o: PublishOptions;
  /** Registration refusals that reset uploads in this run, to stop a loop. */
  #resets = 0;
  readonly author: Author;
  /** This run's upload of each original, by content id. */
  readonly #uploads = new Map<string, OriginalUpload>();

  constructor(options: PublishOptions) {
    this.#o = options;
    this.pending = options.pending;
    this.author = new Author(options, options.pending.organisation);
  }

  /**
   * Stores the next value, one revision on. If the store holds another
   * value, the run ends with `superseded` before it sends anything more.
   */
  async set(next: Partial<PendingPost>): Promise<void> {
    const value = Object.freeze({
      ...this.pending,
      ...next,
      revision: this.pending.revision + 1,
    });
    if (!(await this.#o.save(value))) throw new Stop({ kind: "superseded" });
    this.pending = value;
  }

  async setUpload(contentId: string, state: UploadState): Promise<void> {
    await this.set({
      uploads: Object.freeze({ ...this.pending.uploads, [contentId]: Object.freeze(state) }),
    });
  }

  stop(halt: Halt): never {
    throw new Stop({ ...halt, pending: this.pending });
  }

  checkAbort(): void {
    if (this.#o.signal?.aborted === true) this.stop({ kind: "aborted" });
  }

  retry(reason: RetryReason, after: number | null = null): never {
    this.stop({ kind: "retry", reason, after });
  }

  refuse(code: Refusal["code"], objects: readonly string[] = []): never {
    this.stop(refused(code, objects));
  }

  /** The stop for a hub call that failed with `error`. */
  failed(error: ApiError): never {
    const { part, shared } = this.pending;
    const own = part === null ? [] : collaborationProblemCodes;
    // A save is no request of the posts module.
    const codes = shared?.saves ? organisationProblemCodes : [...postProblemCodes, ...own];
    this.stop(
      hubHalt<PostProblemCode | CollaborationProblemCode | OrganisationProblemCode>(error, codes),
    );
  }

  /** What signs the manifest and the post now. */
  async signer(): Promise<Voice> {
    const signer = await this.author.signer();
    return "kind" in signer ? this.stop(signer) : signer;
  }

  progress(stage: PublishProgress["stage"]): void {
    const { blocks, uploads } = this.pending;
    this.#o.onProgress?.(progressOf(stage, originals(blocks), uploads));
  }

  now(): UnixSeconds {
    return this.#o.clock();
  }

  /**
   * Stores `sentAt` with `next` before a request that may then leave the
   * device (`stamp`), or ends the run with `superseded`.
   */
  async sending(next: (sentAt: number) => Partial<PendingPost>): Promise<void> {
    const stamped = await stamp(this.#o.clock, async (sentAt) => {
      await this.set(next(sentAt));
      return true;
    });
    // The saves were too slow to bound the signed time by `sentAt`.
    if (stamped !== "stored") this.retry("unexpected");
  }

  /** Gives up the manifests this value retired (`giveUp`), before anything else is sent. */
  async deleteRetired(): Promise<void> {
    for (const given of this.pending.retired) {
      this.checkAbort();
      const result = await giveUp(
        {
          client: this.#o.client,
          clock: this.#o.clock,
          signal: this.#o.signal,
          update: async (manifest) => {
            await this.set({ retired: replaced(this.pending.retired, manifest) });
            return true;
          },
        },
        given,
      );
      switch (result.kind) {
        case "gone":
          await this.set({
            retired: Object.freeze(this.pending.retired.filter((other) => other.id !== given.id)),
          });
          break;
        case "in_use":
          // A save whose answer was lost: the draft names it until the next one.
          if (this.pending.shared === null) this.refuse("manifest_in_use");
          await this.set({
            retired: Object.freeze(this.pending.retired.filter((other) => other.id !== given.id)),
          });
          break;
        case "wait":
          this.retry("in_flight", result.after);
          break;
        case "failed":
          this.failed(result.error);
          break;
        case "slow":
          this.retry("unexpected");
          break;
        case "superseded":
          throw new Stop({ kind: "superseded" });
      }
    }
  }

  /** Brings one original to `held`. */
  async upload({ contentId, size, mediaType }: Original): Promise<void> {
    const upload =
      this.#uploads.get(contentId) ??
      new OriginalUpload({
        ...this.#o,
        contentId,
        size,
        mediaType,
        organisation: this.pending.organisation,
        state: () => this.pending.uploads[contentId] ?? { step: "needs_grant", altered: 0 },
        setState: (state) => this.setUpload(contentId, state),
        provider: () => this.pending.provider,
        setProvider: (provider) => this.setProvider(provider),
        onProgress: () => this.progress("uploading"),
      });
    this.#uploads.set(contentId, upload);
    const halt = await upload.run();
    if (halt !== null) this.stop(halt);
  }

  async setProvider(provider: GrantProvider): Promise<void> {
    const before = this.pending.provider;
    if (before?.id === provider.id && before.baseUrl === provider.baseUrl) return;
    // A manifest names the provider of its grants. If the hub moved to
    // another provider, a manifest signed for the old one is given up.
    const moved = before !== null && before.id !== provider.id;
    await this.set({ provider, ...(moved && { manifest: null, retired: retire(this.pending) }) });
  }

  /** Signs the manifest once and registers it until the hub accepted it. */
  async register(): Promise<void> {
    for (;;) {
      this.checkAbort();
      const manifest = this.pending.manifest;
      if (manifest?.registered === true) return;
      if (manifest === null) {
        const provider = this.pending.provider;
        if (provider === null) this.refuse("unexpected");
        const { session, createdAt } = await this.signer();
        const signed = session.signManifest(draftOf(this.pending), fromHex(provider.id), createdAt);
        await this.set({
          manifest: Object.freeze({
            envelope: toBase64Url(signed.envelope),
            id: signed.manifestIdText,
            registered: false,
            sentAt: null,
            organisation: this.pending.organisation,
            signer: toHex(session.deviceKeyId),
          }),
        });
        continue;
      }
      this.progress("registering");
      await this.sending((sentAt) => ({ manifest: Object.freeze({ ...manifest, sentAt }) }));
      const answer = await registerManifest(this.#o.client, manifest, this.#o.signal);
      if (answer.ok) {
        await this.set({
          manifest: Object.freeze({ ...manifest, registered: true, sentAt: null }),
        });
        return;
      }
      const error = answer.error;
      // This copy is settled: only an earlier one may still arrive.
      if (answered(error)) await this.set({ manifest: manifest });
      if (this.author.lostKey(error)) {
        await this.set({ manifest: null, retired: retire(this.pending) });
        continue;
      }
      // The account uploads to another provider now, which holds nothing of the post.
      const moved = error instanceof ApiProblem && error.is("unsupported_location");
      const lost = moved ? Object.keys(this.pending.uploads) : lostOriginals(error);
      if (lost.length > 0 && this.#resets === 0) {
        this.#resets += 1;
        const uploads = { ...this.pending.uploads };
        for (const id of lost) {
          const state = uploads[id];
          if (state !== undefined) {
            uploads[id] = {
              step: "needs_grant",
              altered: state.step === "held" ? 0 : state.altered,
            };
          }
        }
        await this.set({
          uploads: Object.freeze(uploads),
          ...(moved && { provider: null, manifest: null, retired: retire(this.pending) }),
        });
        for (const one of originals(this.pending.blocks)) await this.upload(one);
        continue;
      }
      if (error instanceof ApiProblem && error.is("manifest_deleted")) {
        // The draft was abandoned, or it waited for seven days and the hub
        // deleted what nobody published with. Nothing new is signed for it.
        await this.set({ abandoned: true });
        throw new Stop({ kind: "abandoned" });
      }
      // A signed post names its files.
      const unread = this.pending.post === null ? unreadWithOther(error, this.#o.hasOther) : null;
      if (unread !== null) this.stop(unread);
      this.failed(error);
    }
  }

  /** Sends the signed post: to everybody who may read it, or as a draft to the other side alone. */
  async #deliver({ id, envelope }: PendingSignedPost) {
    const { client, signal } = this.#o;
    const { part, organisation, pages, comments, topic, highlight } = this.pending;
    const { partnership, shared } = this.pending;
    const aborted = signal === undefined ? {} : { signal };
    if (part !== null) {
      const answer = await client.post("/collaborations/requests/{id}/drafts", {
        path: { id: part.request },
        query: actingFor(organisation),
        body: { number: part.number, part: part.part, post: envelope },
        ...aborted,
      });
      return answer.ok ? { kind: "submitted" as const, postId: id } : answer;
    }
    const answer = await client.put("/posts/{post_id}", {
      path: { post_id: id },
      body: {
        post: envelope,
        ...(pages !== null && { pages }),
        ...(comments !== null && { comments }),
        ...(topic !== null && { topic }),
        ...(highlight && { highlight: true }),
        ...(partnership !== null && { partnership }),
        ...(shared !== null &&
          shared.version !== null && { shared_draft: { id: shared.id, version: shared.version } }),
      },
      ...aborted,
    });
    if (!answer.ok) return answer;
    const publication = fromBase64(answer.data.publication);
    return { kind: "published" as const, postId: answer.data.post_id, publication };
  }

  /** Saves the shared draft in place of the version that the person read. A repeat changes nothing. */
  async save({ id, version, list }: SharedDraftOf): Promise<PublishResult> {
    this.checkAbort();
    this.progress("publishing");
    const { blocks, language, paidPartnership, organisation, manifest } = this.pending;
    const { signal } = this.#o;
    const photos = blocks.flatMap((block) => (block.kind === "image" ? [block.image] : []));
    const named = originals(blocks).length === 0 ? null : (list ?? manifest?.id ?? null);
    const answer = await this.#o.client.put("/organisations/{id}/drafts/{draft}", {
      path: { id: organisation ?? "", draft: id },
      body: {
        content: {
          text: blocks.flatMap((block) => (block.kind === "text" ? [block.text] : [])).join("\n\n"),
          language,
          paid_partnership: paidPartnership,
          photos: photos.map(({ contentId, aspectRatio, altText }) => ({
            original: contentId,
            aspect_ratio: aspectRatio,
            alt_text: altText,
          })),
          recording: blocks.map(sharedRecording).find((one) => one !== null) ?? null,
          manifest: named,
        },
        ...(version !== null && { replaces: version }),
      },
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok) {
      // The hub lost the list or withholds it, so the next run signs another.
      if (answer.error instanceof ApiProblem && answer.error.is("draft_photos_missing"))
        await this.set({ manifest: null, retired: retire(this.pending) });
      this.failed(answer.error);
    }
    return { kind: "saved", pending: this.pending, version: answer.data.version, list: named };
  }

  /** Signs the post once and publishes it, or submits it as a draft. */
  async publish(): Promise<PublishResult> {
    for (;;) {
      this.checkAbort();
      const post = this.pending.post;
      if (post === null) {
        const manifest = this.pending.manifest;
        const { session, createdAt } = await this.signer();
        if (manifest !== null && manifest.signer !== toHex(session.deviceKeyId)) {
          // Registered first, so that what it names stays at the provider.
          await this.set({ manifest: null, retired: retire(this.pending) });
          await this.register();
          continue;
        }
        await this.deleteRetired();
        const signed = session.signPost(draftOf(this.pending), {
          ...(manifest !== null && { manifest: fromBase64(manifest.envelope) }),
          createdAt,
        });
        await this.set({
          post: Object.freeze({
            envelope: toBase64Url(signed.envelope),
            id: signed.postIdText,
            sentAt: null,
          }),
        });
        continue;
      }
      this.progress("publishing");
      // No other copy may be at the hub or on its way.
      const first = post.sentAt === null;
      await this.sending((sentAt) => ({ post: Object.freeze({ ...post, sentAt }) }));
      const sent = await this.#deliver(post);
      if (!("error" in sent)) return { ...sent, pending: this.pending };
      const { error } = sent;
      if (
        error instanceof ApiProblem &&
        (error.is("manifest_mismatch") || error.is("media_not_scanned")) &&
        this.pending.manifest !== null &&
        this.#resets < 2
      ) {
        // The hub holds no scanned manifest of that id: register it again.
        this.#resets += 1;
        await this.set({
          manifest: Object.freeze({ ...this.pending.manifest, registered: false }),
        });
        await this.register();
        continue;
      }
      if (postStanding(error, first, this.pending.part !== null) === "not_published")
        await this.set({ post: null });
      // This copy is settled: only an earlier one may still arrive.
      else if (answered(error)) await this.set({ post });
      if (this.author.lostKey(error)) {
        if (this.pending.post === null) continue;
        // An earlier copy may be published: another post could be a second one.
        this.refuse("voice_key_ended");
      }
      this.failed(error);
    }
  }
}

/**
 * Publishes `options.pending`, from wherever it stopped: uploads the
 * originals the provider does not hold, registers the manifest, publishes
 * the post. For a shared draft it saves instead, and signs no post. It first stores the value one revision on, so a second run or
 * an abandon of the same value ends with `superseded` at its next save. It
 * never waits: a step that must wait ends the run with `retry` and the
 * seconds to wait.
 */
export async function publishPost(options: PublishOptions): Promise<PublishResult> {
  const run = new Run(options);
  try {
    if (run.pending.abandoned) return { kind: "abandoned" };
    await run.set({});
    await run.deleteRetired();
    const { shared } = run.pending;
    if (shared?.saves && shared.list !== null) return await run.save(shared);
    const all = originals(run.pending.blocks);
    // Nothing goes up that no key here can list.
    if (all.length > 0 && run.pending.manifest === null) await run.signer();
    // Of an upload in parts the provider says first how much of it is still there.
    const states = Object.values(run.pending.uploads);
    const isResumed = states.some((state) => state.step === "granted" && state.reached);
    if (!isResumed && states.some(({ step }) => step !== "held")) run.progress("uploading");
    // Each original once: a draft shows an original in one block.
    for (const one of all) await run.upload(one);
    if (all.length > 0) await run.register();
    return await (shared?.saves ? run.save(shared) : run.publish());
  } catch (error: unknown) {
    if (error instanceof Stop) return error.result;
    if (error instanceof CryptoError) {
      return {
        kind: "refused",
        pending: run.pending,
        refusal: { code: "unexpected", objects: [], block: null },
      };
    }
    throw error;
  } finally {
    run.author.dispose();
  }
}

/** What `abandonPost` found. */
export type Abandoned =
  /**
   * The hub holds no live manifest of the pending post and no post, and no
   * request sent before can change that: a late registration finds its
   * manifest deleted, and a late text post can no longer arrive.
   */
  | { readonly kind: "abandoned" }
  /**
   * The hub serves the post, or keeps a manifest for a post it published:
   * there is nothing to give up. `postId` is its id, if this value signed it.
   */
  | { readonly kind: "published"; readonly postId: string | null }
  /**
   * A copy of the text post, or of a registration the hub would take now,
   * may still reach the hub. Call again with `pending` after `after`
   * seconds: the post may be published by then, and if not, it never will.
   * For a text post `after` counts by the hub's clock, from the `Date` of
   * its answer, and has no upper bound: a device clock that was a day
   * ahead of the hub's when the post was sent gives a day, and a `Date` far
   * in the past gives years. A caller caps its own timer.
   */
  | { readonly kind: "in_flight"; readonly pending: PendingPost; readonly after: number }
  /**
   * The hub could not be reached or asked to wait, the store was too slow,
   * or the hub's 404 for a text post sent without an answer carried no
   * `Date` this module can read, so nothing shows that no copy can still
   * come: call again with `pending`. `error` is the hub's answer, if one
   * came.
   */
  | { readonly kind: "retry"; readonly pending: PendingPost; readonly error: ApiError | null }
  /**
   * The hub no longer accepts this device (`wrong_signer`): it was signed
   * out or revoked, and cannot delete what is left. `pending` names the
   * manifests: another device of the account, or this one signed in again,
   * can abandon it.
   */
  | { readonly kind: "device_not_accepted"; readonly pending: PendingPost }
  /** The store holds a newer value: read it, and abandon that one. */
  | { readonly kind: "superseded" };

export interface AbandonOptions {
  /** A client of the hub that signs with the session of the account, reading `clock`. */
  readonly client: ApiClient;
  /** The device clock, the one the client's signer reads. */
  readonly clock: Clock;
  /** The value as the store holds it now. */
  readonly pending: PendingPost;
  /** The store's compare and set, as for `publishPost`. */
  readonly save: SavePending;
  readonly signal?: AbortSignal;
}

/** Whether the signed list of the author's own posts holds the post `id`. */
async function inOwnList(
  { client, pending, signal }: AbandonOptions,
  id: string,
): Promise<{ readonly held: boolean } | { readonly error: ApiError }> {
  let cursor: string | null | undefined;
  do {
    const answer = await client.get("/posts/own", {
      query: { limit: 50, ...actingFor(pending.organisation), ...(cursor && { cursor }) },
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok) return isRoleGone(answer.error) ? { held: false } : { error: answer.error };
    if (answer.data.posts.some((post) => post.post_id === id)) return { held: true };
    cursor = answer.data.next_cursor;
  } while (cursor);
  return { held: false };
}

/**
 * Gives up a pending post. It takes the value first (`abandoned`, one
 * revision on), so a run of `publishPost` on it sends nothing more and no
 * later run publishes it. Then, if a post was signed, it asks the hub for
 * it with the public `GET /posts/{post_id}`, which serves no post that
 * only some may read: for a post with `pages`, or by an organisation, a 404
 * there says nothing yet, and the author's own list decides. A post the hub holds answers
 * `published`. A post it deleted is not served, so the abandon goes on and
 * deletes the manifests. A text post that may still be on its way answers
 * `in_flight` until the `Date` of the hub's 404 is `POST_SETTLED_SECS`
 * after it was sent, and the next call asks the hub again; a 404 without a
 * readable `Date` answers `retry`. A post with images does not wait: a
 * copy that arrives after its manifest's deletion is refused.
 *
 * Then it gives up the manifest and every manifest the value retired, so
 * their leases end and the provider can drop the bytes, and no
 * registration still in flight brings one back (`giveUp`). A manifest a
 * published post names is kept by the hub (`manifest_in_use`), and this
 * answers `published`. Last it gives up a video or a file of sound that no
 * manifest names: Whitespace would keep it for hours, also for a post whose
 * files go to the person's own storage node.
 */
export async function abandonPost(options: AbandonOptions): Promise<Abandoned> {
  const { client, clock, signal } = options;
  let left = options.pending;
  const set = async (next: Partial<PendingPost>): Promise<boolean> => {
    const value = Object.freeze({ ...left, ...next, revision: left.revision + 1 });
    if (!(await options.save(value))) return false;
    left = value;
    return true;
  };
  const failed = (error: ApiError): Abandoned =>
    error instanceof ApiProblem &&
    error.is("wrong_signer") &&
    (error.status === 401 || error.status === 403)
      ? { kind: "device_not_accepted", pending: left }
      : { kind: "retry", pending: left, error };
  if (!(await set({ abandoned: true }))) return { kind: "superseded" };
  const post = left.post;
  // A late copy of a draft is a draft and no post, and its manifest stays with it.
  if (post !== null && left.part === null) {
    const answer = await client.get("/posts/{post_id}", {
      path: { post_id: post.id },
      ...(signal !== undefined && { signal }),
    });
    if (answer.ok) return { kind: "published", postId: post.id };
    const error = answer.error;
    if (!(error instanceof ApiProblem && error.status === 404 && error.is("post_not_found"))) {
      return { kind: "retry", pending: left, error };
    }
    if (left.pages !== null || left.organisation !== null) {
      const own = await inOwnList(options, post.id);
      if ("error" in own) return failed(own.error);
      if (own.held) return { kind: "published", postId: post.id };
    }
    // A text post names no manifest whose deletion would stop a late copy:
    // only the hub's clock shows that none can come.
    if (left.manifest === null && post.sentAt !== null) {
      const now = hubTime(error.read().headers);
      if (now === null) return { kind: "retry", pending: left, error };
      const due = post.sentAt + POST_SETTLED_SECS;
      if (now < due) return { kind: "in_flight", pending: left, after: due - now };
    }
  }
  if (left.manifest !== null && !(await set({ manifest: null, retired: retire(left) }))) {
    return { kind: "superseded" };
  }
  for (const given of left.retired) {
    const result = await giveUp(
      {
        client,
        clock,
        signal,
        update: (manifest) => set({ retired: replaced(left.retired, manifest) }),
      },
      given,
    );
    switch (result.kind) {
      case "gone":
        if (
          !(await set({
            retired: Object.freeze(left.retired.filter((other) => other.id !== given.id)),
          }))
        ) {
          return { kind: "superseded" };
        }
        break;
      case "in_use":
        return { kind: "published", postId: post?.id ?? null };
      case "wait":
        return { kind: "in_flight", pending: left, after: result.after };
      case "failed":
        return failed(result.error);
      case "slow":
        return { kind: "retry", pending: left, error: null };
      case "superseded":
        return { kind: "superseded" };
    }
  }
  for (const { contentId, mediaType } of originals(left.blocks)) {
    const code = SCANNED[mediaType];
    const step = left.uploads[contentId]?.step ?? "needs_grant";
    if (code === undefined || step === "needs_grant") continue;
    const answer = await client.delete("/media/scans/{media_type}/{content_id}", {
      path: { media_type: code, content_id: contentId },
      query: actingFor(left.organisation),
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok && !isRoleGone(answer.error)) return failed(answer.error);
  }
  return { kind: "abandoned" };
}
