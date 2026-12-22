// Publishing a post with images: upload each original to the hub's hosted
// provider over the storage HTTP binding, register the media manifest,
// publish the post. One value, `PendingPost`, holds everything a retry
// needs, and `publishPost` advances it from wherever it stopped, so running
// it again, or after any lost answer, ends with one manifest, one post and
// no upload of an object the provider holds. Every new value is one
// revision past the one before, and the store keeps it only if it still
// holds that one, so one run, or one abandon, advances a value at a time.
// The README ("The state machine") names every state and answer.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type FetchFunction,
  knownCode,
  type MediaProblemCode,
  mediaProblemCodes,
  type PostProblemCode,
  postProblemCodes,
} from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import type {
  AspectRatioCode,
  Clock,
  DraftFault,
  PostDraft,
  Session,
  UnixSeconds,
  WhitespaceCrypto,
} from "./core.ts";
import { CryptoError } from "./errors.ts";

/** The role code of an original (storage protocol section 7.2). */
const ORIGINAL = 1;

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
export const DEFAULT_WAIT = 5;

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

export type PendingBlock =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "image"; readonly image: PendingImage };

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
   * followed by `404`.
   */
  | {
      readonly step: "granted";
      readonly grant: string;
      readonly grantId: string;
      readonly expiresAt: number;
      readonly sent: boolean;
      readonly rounds: number;
      readonly altered: number;
    }
  /** The provider holds the object. */
  | { readonly step: "held" };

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
  /** The hosted provider the grants name, once the first grant arrived. */
  readonly provider: { readonly id: string; readonly baseUrl: string } | null;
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

/** What `preparePost` and `revisePost` return. */
export type Prepared =
  | { readonly ok: true; readonly pending: PendingPost }
  | {
      readonly ok: false;
      readonly fault: DraftFault | { readonly code: "post_signed" | "abandoned" };
    };

function draftOf(blocks: readonly PendingBlock[], language: string | null): PostDraft {
  const draft = blocks.map((block) =>
    block.kind === "text"
      ? block
      : {
          kind: "image" as const,
          image: { ...block.image, contentId: fromHex(block.image.contentId) },
        },
  );
  return language === null ? { blocks: draft } : { blocks: draft, language };
}

function pendingBlocks(draft: PostDraft): readonly PendingBlock[] {
  return Object.freeze(
    draft.blocks.map((block) =>
      block.kind === "text"
        ? Object.freeze({ kind: "text" as const, text: block.text })
        : Object.freeze({
            kind: "image" as const,
            image: Object.freeze({
              contentId: toHex(block.image.contentId),
              size: block.image.size,
              mediaType: block.image.mediaType,
              width: block.image.width,
              height: block.image.height,
              aspectRatio: block.image.aspectRatio,
              altText: block.image.altText ?? "",
            }),
          }),
    ),
  );
}

function images(blocks: readonly PendingBlock[]): PendingImage[] {
  return blocks.flatMap((block) => (block.kind === "image" ? [block.image] : []));
}

/** Whether two lists name the same originals with the same sizes and types. */
function sameOriginals(a: readonly PendingImage[], b: readonly PendingImage[]): boolean {
  const key = (image: PendingImage) => `${image.contentId}/${image.size}/${image.mediaType}`;
  const left = a.map(key).sort();
  const right = b.map(key).sort();
  return left.length === right.length && left.every((item, i) => item === right[i]);
}

/**
 * A new pending post for `draft`, after the checks of `checkPostDraft`: a
 * fault comes back before anything is uploaded. The image bytes stay with
 * the caller, who gives them to `publishPost` by content id.
 */
export function preparePost(crypto: WhitespaceCrypto, draft: PostDraft): Prepared {
  const fault = crypto.checkPostDraft(draft);
  if (fault !== null) return { ok: false, fault };
  const blocks = pendingBlocks(draft);
  const uploads: Record<string, UploadState> = {};
  for (const image of images(blocks))
    uploads[image.contentId] = { step: "needs_grant", altered: 0 };
  return {
    ok: true,
    pending: Object.freeze({
      format: 1,
      revision: 0,
      abandoned: false,
      blocks,
      language: draft.language ?? null,
      provider: null,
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
 * Text, alt text and language may change at any step before the post is
 * signed: the manifest stays. A change of the images keeps the uploads of
 * the originals that stay, and gives up the manifest, which `abandonPost`
 * or the next `publishPost` deletes at the hub. Once the post is signed it
 * may be published, so a revision fails with `post_signed` until an answer
 * of the hub proved that it holds no copy (`postAnswers`). An abandoned
 * value fails with `abandoned`. The new value is one revision past
 * `pending`, for the store's compare and set.
 */
export function revisePost(
  crypto: WhitespaceCrypto,
  pending: PendingPost,
  draft: PostDraft,
): Prepared {
  if (pending.abandoned) return { ok: false, fault: { code: "abandoned" } };
  if (pending.post !== null) return { ok: false, fault: { code: "post_signed" } };
  const prepared = preparePost(crypto, draft);
  if (!prepared.ok) return prepared;
  const next = prepared.pending;
  if (sameOriginals(images(pending.blocks), images(next.blocks))) {
    return {
      ok: true,
      pending: Object.freeze({
        ...pending,
        revision: pending.revision + 1,
        blocks: next.blocks,
        language: next.language,
      }),
    };
  }
  const uploads: Record<string, UploadState> = {};
  for (const id of Object.keys(next.uploads)) {
    uploads[id] = pending.uploads[id] ?? { step: "needs_grant", altered: 0 };
  }
  return {
    ok: true,
    pending: Object.freeze({
      ...pending,
      revision: pending.revision + 1,
      blocks: next.blocks,
      language: next.language,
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
  /** An earlier upload under the same grant may still be running (binding section 5.5). */
  | "upload_running"
  /** An answer that should not come, such as an object missing again right after its upload. */
  | "unexpected"
  /**
   * A registration of a manifest this value gave up may still reach the
   * hub, and the hub would not refuse it now: wait until no copy can
   * arrive (`LATE_REQUEST_SECS`), then the manifest can be deleted for good.
   */
  | "in_flight";

/** A refusal that needs the person or the app to change something. */
export interface Refusal {
  /**
   * The hub's or the provider's code: the media and posts codes of
   * `@whitespace/api-client`, the provider codes of storage HTTP binding
   * section 9, or a code of this module (`LocalCode`).
   */
  readonly code: MediaProblemCode | PostProblemCode | ProviderCode | LocalCode;
  /** The content ids at fault, from the problem's `objects` or the upload. */
  readonly objects: readonly string[];
  /** The block at fault, counted from 0, for a post refusal. */
  readonly block: number | null;
}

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
 * - `unsafe_address`: a provider address this module does not send to
 *   (`isSafeAddress`).
 * - `device_not_accepted`: the hub no longer accepts this device's key, for
 *   the request or for what it signed (`wrong_signer`): it was signed out or
 *   revoked. Only signing in again helps.
 * - `device_clock`: the device clock and the hub's disagree: the hub found a
 *   request or a signed time outside its window (`expired`,
 *   `not_yet_valid`), or a grant the hub gave in this run had expired by the
 *   device clock already.
 * - `unexpected`: an answer no rule of the binding or the API gives.
 */
export type LocalCode =
  | "bytes_changed"
  | "bytes_altered"
  | "unsafe_address"
  | "device_not_accepted"
  | "device_clock"
  | "unexpected";

export type PublishResult =
  /** The hub published the post. `publication` is the record it signed. */
  | {
      readonly kind: "published";
      readonly pending: PendingPost;
      readonly postId: string;
      readonly publication: Uint8Array;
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
  /** Bytes of the originals the provider holds, of `totalBytes`. */
  readonly heldBytes: number;
  readonly totalBytes: number;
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

export interface PublishOptions {
  readonly crypto: WhitespaceCrypto;
  /** The session of the account that publishes. It signs the manifest and the post. */
  readonly session: Session;
  /** A client of the hub that signs with `session`. */
  readonly client: ApiClient;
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
  /** The bytes of the original with this content id, as the person picked them. */
  readonly bytes: (contentId: string) => Promise<Uint8Array | Blob>;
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

/** A result that carries the value, without it: `Run.stop` adds it. */
type Outcome = PublishResult extends infer R
  ? R extends { readonly pending: PendingPost }
    ? Omit<R, "pending">
    : never
  : never;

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
 * step 5 (a published post gets 200 there), proves it; a check that depends
 * on what changed since the first copy (a key revoked or signed out, a
 * manifest deleted, an expiry passed) does not.
 */
type PostStanding = "published" | "not_published" | "unknown";

/** `PostStanding` of a refusal of a later copy, for each code of the posts module. */
const postAnswers: Readonly<Record<PostProblemCode, PostStanding>> = Object.freeze({
  // Steps 1 to 3 and the parts of step 4 that read only the bytes: every
  // copy gets the same answer.
  malformed: "not_published",
  over_limit: "not_published",
  unknown_version: "not_published",
  unknown_critical_extension: "not_published",
  unsupported_algorithm: "not_published",
  wrong_structure_type: "not_published",
  post_id_mismatch: "not_published",
  bad_signature: "not_published",
  wrong_account: "not_published",
  expiring_manifest: "not_published",
  unknown_source: "not_published",
  media_mismatch: "not_published",
  // The hub clock never goes back, so a created at too far ahead now was
  // too far ahead for every earlier copy.
  not_yet_valid: "not_published",
  // Step 4, but it depends on records that change: a key revoked or signed
  // out after the first copy, a manifest deleted after the post was.
  wrong_signer: "unknown",
  manifest_mismatch: "unknown",
  expired: "unknown",
  // Step 5.
  post_deleted: "published",
  // Step 6 comes after step 5, where a published post gets 200.
  unsupported_block: "not_published",
  invalid_characters: "not_published",
  not_normalized: "not_published",
  invalid_format: "not_published",
  cluster_too_long: "not_published",
  too_long: "not_published",
  unused_media: "not_published",
  aspect_mismatch: "not_published",
  media_not_scanned: "not_published",
  // The route does not answer these. Should one come, it proves nothing.
  post_not_found: "unknown",
  invalid_cursor: "unknown",
  invalid_limit: "unknown",
  account_deleted: "unknown",
});

/**
 * What `error`, the answer to a `PUT /posts/{post_id}`, proves about the
 * post, `first` if no earlier copy of it was sent.
 */
function postStanding(error: ApiError, first: boolean): PostStanding {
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
function hubTime(headers: Headers): number | null {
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

/** A provider's problem code, read from at most 4 KiB of the body (binding section 8.6). */
export async function providerCode(response: Response): Promise<string | null> {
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

export function concat(chunks: readonly Uint8Array[], length: number): Uint8Array {
  const out = new Uint8Array(length);
  let at = 0;
  for (const chunk of chunks) {
    out.set(chunk, at);
    at += chunk.length;
  }
  return out;
}

/** The result of uploading one original to the provider. */
export type UploadOriginalResult =
  | { readonly kind: "held"; readonly grantsUsed: number }
  | { readonly kind: "retry"; readonly reason: RetryReason; readonly after: number | null }
  | {
      readonly kind: "refused";
      readonly code: ProviderCode | LocalCode | MediaProblemCode;
      readonly objects: readonly string[];
    }
  | { readonly kind: "aborted" };

class UploadExit {
  readonly result: UploadOriginalResult;
  constructor(result: UploadOriginalResult) {
    this.result = result;
  }
}

/**
 * Brings one original to `held` at the hosted provider, or says why not.
 * Both the post road and the story road call this, so it is the one place
 * that asks for a grant, sends bytes and decides what each answer means.
 */
export async function uploadOneOriginal(o: {
  readonly crypto: WhitespaceCrypto;
  readonly client: ApiClient;
  readonly fetch: FetchFunction;
  readonly clock: Clock;
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: string;
  readonly bytes: () => Promise<Uint8Array | Blob>;
  readonly state: UploadState;
  readonly provider: { readonly id: string; readonly baseUrl: string } | null;
  readonly grantsUsed?: number;
  readonly onState: (state: UploadState) => Promise<void>;
  readonly onProvider: (provider: {
    readonly id: string;
    readonly baseUrl: string;
  }) => Promise<void>;
  readonly signal?: AbortSignal;
  readonly onProgress?: () => void;
}): Promise<UploadOriginalResult> {
  const { crypto, client, clock, contentId, size, signal } = o;
  let grantCount = o.grantsUsed ?? 0;
  let baseUrl = o.provider?.baseUrl ?? "";

  if (o.state.step === "held") return { kind: "held", grantsUsed: grantCount };

  let grant: { token: string; id: string; expiresAt: number } | null = null;
  let sent = false;
  let altered: number;
  let rounds = 0;
  let thisCall = false;

  if (o.state.step === "granted") {
    grant = {
      token: o.state.grant,
      id: o.state.grantId,
      expiresAt: o.state.expiresAt,
    };
    sent = o.state.sent;
    rounds = o.state.rounds;
    altered = o.state.altered;
  } else {
    altered = o.state.altered;
  }

  const retryWith = (reason: RetryReason, after: number | null = null): UploadOriginalResult => ({
    kind: "retry",
    reason,
    after,
  });

  const refuse = (
    code: ProviderCode | LocalCode | MediaProblemCode,
    objects: readonly string[] = [],
  ): UploadOriginalResult => ({
    kind: "refused",
    code,
    objects: Object.freeze([...objects]),
  });

  const classifyHub = (error: ApiError): UploadOriginalResult => {
    switch (error.kind) {
      case "network":
        return error.aborted ? { kind: "aborted" } : retryWith("network");
      case "problem": {
        const data = error.read();
        if (error.is("rate_limited")) return retryWith("rate_limited", retryAfter(data.headers));
        if (
          error.status >= 500 ||
          error.is("unavailable") ||
          error.is("busy") ||
          error.is("hub_key_unusable")
        ) {
          return retryWith("unavailable", retryAfter(data.headers));
        }
        if (error.is("wrong_signer") && (error.status === 401 || error.status === 403)) {
          return refuse("device_not_accepted");
        }
        if (
          (error.status === 401 && (error.is("expired") || error.is("not_yet_valid"))) ||
          (error.status === 422 && error.is("not_yet_valid"))
        ) {
          return refuse("device_clock");
        }
        return refuse(knownCode(error, mediaProblemCodes) ?? "unexpected", data.objects ?? []);
      }
      case "response":
        return error.status >= 500 ? retryWith("unavailable", DEFAULT_WAIT) : refuse("unexpected");
      default:
        return refuse("unexpected");
    }
  };

  const pFetch = async (url: string, init: RequestInit): Promise<Response | null> => {
    if (signal?.aborted) throw new UploadExit({ kind: "aborted" });
    try {
      return await o.fetch(url, {
        ...providerRequest,
        ...init,
        ...(signal !== undefined && { signal }),
      });
    } catch {
      if (signal?.aborted) throw new UploadExit({ kind: "aborted" });
      return null;
    }
  };

  const holds = async (): Promise<boolean | null> => {
    const r = await pFetch(`${baseUrl}/v1/objects/${contentId}`, {
      method: "HEAD",
    });
    if (r === null) return null;
    if (r.status === 200) return true;
    if (r.status === 404) return false;
    if (r.status === 429) throw new UploadExit(retryWith("rate_limited", retryAfter(r.headers)));
    if (r.status === 503) throw new UploadExit(retryWith("unavailable", retryAfter(r.headers)));
    return null;
  };

  const readBytes = async (): Promise<Uint8Array<ArrayBuffer>> => {
    const given = await o.bytes();
    const bytes: Uint8Array<ArrayBuffer> =
      given instanceof Uint8Array
        ? new Uint8Array(given)
        : new Uint8Array(await given.arrayBuffer());
    if (bytes.length !== size || crypto.contentIdText(bytes) !== contentId) {
      throw new UploadExit(refuse("bytes_changed", [contentId]));
    }
    return bytes;
  };

  try {
    for (;;) {
      if (signal?.aborted === true) return { kind: "aborted" };

      if (grant === null) {
        grantCount += 1;
        if (grantCount > 2) return refuse("unexpected", [contentId]);
        const code = crypto.mediaTypeCode(o.mediaType);
        if (code === null) return refuse("unknown_media_type", [contentId]);
        const answer = await client.post("/media/grants", {
          body: {
            content_id: contentId,
            size,
            media_type: code,
            role: ORIGINAL,
          },
          ...(signal !== undefined && { signal }),
        });
        if (!answer.ok) return classifyHub(answer.error);
        const data = answer.data;
        if (!isSafeAddress(data.base_url)) return refuse("unsafe_address");
        baseUrl = data.base_url;
        await o.onProvider(Object.freeze({ id: data.provider_id, baseUrl: data.base_url }));
        if (data.expires_at <= clock()) return refuse("device_clock", [contentId]);
        grant = {
          token: data.grant,
          id: data.grant_id,
          expiresAt: data.expires_at,
        };
        thisCall = true;
        sent = false;
        rounds = 0;
        await o.onState({
          step: "granted",
          grant: data.grant,
          grantId: data.grant_id,
          expiresAt: data.expires_at,
          sent: false,
          rounds: 0,
          altered,
        });
        continue;
      }

      if (grant.expiresAt <= clock()) {
        if (thisCall) return refuse("device_clock", [contentId]);
        await o.onState({ step: "needs_grant", altered });
        grant = null;
        continue;
      }

      if (sent) {
        const held = await holds();
        if (held === true) {
          await o.onState({ step: "held" });
          return { kind: "held", grantsUsed: grantCount };
        }
        if (held === null) return retryWith("network");
      }

      const bytes = await readBytes();
      if (!sent) {
        sent = true;
        await o.onState({
          step: "granted",
          grant: grant.token,
          grantId: grant.id,
          expiresAt: grant.expiresAt,
          sent: true,
          rounds,
          altered,
        });
      }
      o.onProgress?.();
      const response = await pFetch(`${baseUrl}/v1/uploads`, {
        method: "POST",
        headers: {
          "Whitespace-Grant": grant.token,
          "Content-Type": "application/octet-stream",
        },
        body: bytes,
      });

      if (response === null) {
        const held = await holds();
        if (held === true) {
          await o.onState({ step: "held" });
          return { kind: "held", grantsUsed: grantCount };
        }
        return retryWith("network");
      }

      if (response.status === 204) {
        await o.onState({ step: "held" });
        o.onProgress?.();
        return { kind: "held", grantsUsed: grantCount };
      }

      const pCode = await providerCode(response);
      switch (pCode) {
        case "grant_in_use": {
          const held = await holds();
          if (held === true) {
            await o.onState({ step: "held" });
            return { kind: "held", grantsUsed: grantCount };
          }
          if (held === null) return retryWith("network");
          rounds += 1;
          if (rounds >= MAX_ROUNDS) {
            await o.onState({ step: "needs_grant", altered });
            grant = null;
            continue;
          }
          await o.onState({
            step: "granted",
            grant: grant.token,
            grantId: grant.id,
            expiresAt: grant.expiresAt,
            sent: true,
            rounds,
            altered,
          });
          return retryWith("upload_running", DEFAULT_WAIT);
        }
        case "rate_limited":
        case "unavailable": {
          const left = Math.max(1, grant.expiresAt - clock());
          const wait = Math.min(retryAfter(response.headers), left);
          return retryWith(pCode === "rate_limited" ? "rate_limited" : "unavailable", wait);
        }
        case "reservation_lost":
        case "provider_failure":
        case "request_timeout":
          return retryWith("unavailable", DEFAULT_WAIT);
        case "size_mismatch":
        case "hash_mismatch": {
          altered += 1;
          if (altered >= MAX_ALTERED) return refuse("bytes_altered", [contentId]);
          await o.onState({
            step: "granted",
            grant: grant.token,
            grantId: grant.id,
            expiresAt: grant.expiresAt,
            sent: true,
            rounds,
            altered,
          });
          return retryWith("unexpected");
        }
        case "delisted":
        case "account_not_served":
        case "too_large":
        case "unknown_media_type":
          return refuse(pCode, [contentId]);
        default:
          if (response.status >= 500) return retryWith("unavailable", retryAfter(response.headers));
          await o.onState({ step: "needs_grant", altered });
          grant = null;
      }
    }
  } catch (error: unknown) {
    if (error instanceof UploadExit) return error.result;
    throw error;
  }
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

/** Whether an answer came from the hub's handler or before it: no copy of that request is left. */
export function answered(error: ApiError): boolean {
  return error instanceof ApiProblem && error.status < 500;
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
    code === "unsupported_location" ||
    code === "media_type_not_supported" ||
    (code?.startsWith("image_") ?? false)
  );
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
    const answer = await client.put("/media/manifests/{manifest_id}", {
      path: { manifest_id: manifest.id },
      body: { manifest: manifest.envelope },
      ...(signal !== undefined && { signal }),
    });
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
      if (error.is("manifest_deleted") || neverRegisters(error)) return { kind: "gone" };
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
    ...(signal !== undefined && { signal }),
  });
  if (answer.ok) return { kind: "gone" };
  const error = answer.error;
  if (error instanceof ApiProblem && error.is("manifest_in_use")) return { kind: "in_use" };
  // Registered and then not found: the account's rows were erased. Not
  // registered: no copy can arrive any more.
  if (error instanceof ApiProblem && error.is("manifest_not_found")) return { kind: "gone" };
  return { kind: "failed", error };
}

/** `list` with `manifest` in place of the entry with its id. */
function replaced(
  list: readonly PendingManifest[],
  manifest: PendingManifest,
): readonly PendingManifest[] {
  return Object.freeze(
    list.map((other) => (other.id === manifest.id ? Object.freeze(manifest) : other)),
  );
}

/** A run of `publishPost`, with the value it advances. */
class Run {
  pending: PendingPost;
  readonly #o: PublishOptions;
  readonly #fetch: FetchFunction;
  /** Registration refusals that reset uploads in this run, to stop a loop. */
  #resets = 0;
  /** Grants used per content id across upload calls in this run. */
  readonly #grants = new Map<string, number>();

  constructor(options: PublishOptions) {
    this.#o = options;
    this.pending = options.pending;
    this.#fetch = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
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

  stop(result: Outcome): never {
    throw new Stop({ ...result, pending: this.pending });
  }

  checkAbort(): void {
    if (this.#o.signal?.aborted === true) this.stop({ kind: "aborted" });
  }

  retry(reason: RetryReason, after: number | null = null): never {
    this.stop({ kind: "retry", reason, after });
  }

  refuse(
    code: Refusal["code"],
    objects: readonly string[] = [],
    block: number | null = null,
  ): never {
    this.stop({ kind: "refused", refusal: { code, objects: Object.freeze([...objects]), block } });
  }

  /** The stop for a hub call that failed with `error`. */
  failed(error: ApiError): never {
    switch (error.kind) {
      case "network":
        if (error.aborted) this.stop({ kind: "aborted" });
        this.retry("network");
        break;
      case "problem": {
        const data = error.read();
        if (error.is("rate_limited")) this.retry("rate_limited", retryAfter(data.headers));
        if (
          error.status >= 500 ||
          error.is("unavailable") ||
          error.is("busy") ||
          error.is("hub_key_unusable")
        ) {
          this.retry("unavailable", retryAfter(data.headers));
        }
        // The request's key (401) or the key that signed the manifest or
        // the post (403): both are this device's.
        if (error.is("wrong_signer") && (error.status === 401 || error.status === 403)) {
          this.refuse("device_not_accepted");
        }
        // A request time (401) or a signed created at (422) outside the
        // hub's window of 300 seconds.
        if (
          (error.status === 401 && (error.is("expired") || error.is("not_yet_valid"))) ||
          (error.status === 422 && error.is("not_yet_valid"))
        ) {
          this.refuse("device_clock");
        }
        const code =
          knownCode(error, mediaProblemCodes) ?? knownCode(error, postProblemCodes) ?? "unexpected";
        this.refuse(code, data.objects ?? [], data.block);
        break;
      }
      case "response":
        if (error.status >= 500) this.retry("unavailable", DEFAULT_WAIT);
        this.refuse("unexpected");
        break;
      case "redirect":
      case "signature":
      case "request":
        this.refuse("unexpected");
    }
    return this.refuse("unexpected");
  }

  progress(stage: PublishProgress["stage"]): void {
    const all = images(this.pending.blocks);
    const held = all.filter((image) => this.pending.uploads[image.contentId]?.step === "held");
    this.#o.onProgress?.({
      stage,
      held: held.length,
      total: all.length,
      heldBytes: held.reduce((sum, image) => sum + image.size, 0),
      totalBytes: all.reduce((sum, image) => sum + image.size, 0),
    });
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
          this.refuse("manifest_in_use");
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

  /** Brings one original to `held` through `uploadOneOriginal`. */
  async upload(image: PendingImage): Promise<void> {
    const id = image.contentId;
    const state = this.pending.uploads[id] ?? {
      step: "needs_grant" as const,
      altered: 0,
    };
    if (state.step === "held") return;
    const result = await uploadOneOriginal({
      crypto: this.#o.crypto,
      client: this.#o.client,
      fetch: this.#fetch,
      clock: this.#o.clock,
      contentId: id,
      size: image.size,
      mediaType: image.mediaType,
      bytes: () => this.#o.bytes(id),
      state,
      provider: this.pending.provider,
      grantsUsed: this.#grants.get(id) ?? 0,
      onState: (next) => this.setUpload(id, next),
      onProvider: async (provider) => {
        const current = this.pending.provider;
        if (
          current === null ||
          current.id !== provider.id ||
          current.baseUrl !== provider.baseUrl
        ) {
          const moved = current !== null && current.id !== provider.id;
          await this.set({
            provider: Object.freeze(provider),
            ...(moved && {
              manifest: null,
              retired: retire(this.pending),
            }),
          });
        }
      },
      ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
      onProgress: () => this.progress("uploading"),
    });
    switch (result.kind) {
      case "held":
        this.#grants.set(id, result.grantsUsed);
        return;
      case "retry":
        return this.retry(result.reason, result.after);
      case "refused":
        return this.refuse(result.code, result.objects);
      case "aborted":
        return this.stop({ kind: "aborted" });
    }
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
        const signed = this.#o.session.signManifest(
          draftOf(this.pending.blocks, this.pending.language),
          fromHex(provider.id),
          this.now(),
        );
        await this.set({
          manifest: Object.freeze({
            envelope: toBase64Url(signed.envelope),
            id: signed.manifestIdText,
            registered: false,
            sentAt: null,
          }),
        });
        continue;
      }
      this.progress("registering");
      await this.sending((sentAt) => ({ manifest: Object.freeze({ ...manifest, sentAt }) }));
      const answer = await this.#o.client.put("/media/manifests/{manifest_id}", {
        path: { manifest_id: manifest.id },
        body: { manifest: manifest.envelope },
        ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
      });
      if (answer.ok) {
        await this.set({
          manifest: Object.freeze({ ...manifest, registered: true, sentAt: null }),
        });
        return;
      }
      const error = answer.error;
      // This copy is settled: only an earlier one may still arrive.
      if (answered(error)) await this.set({ manifest: manifest });
      if (error instanceof ApiProblem) {
        const objects = error.read().objects ?? [];
        if (
          (error.is("objects_missing") || error.is("size_mismatch") || error.is("hash_mismatch")) &&
          objects.length > 0 &&
          this.#resets === 0
        ) {
          // The provider lost them or never got them: upload them again
          // under new grants, then register the same manifest.
          this.#resets += 1;
          const uploads = { ...this.pending.uploads };
          for (const id of objects) {
            const state = uploads[id];
            if (state !== undefined) {
              uploads[id] = {
                step: "needs_grant",
                altered: state.step === "held" ? 0 : state.altered,
              };
            }
          }
          await this.set({ uploads: Object.freeze(uploads) });
          for (const image of images(this.pending.blocks)) await this.upload(image);
          continue;
        }
        if (error.is("manifest_deleted")) {
          // Only the account deletes its manifests: the draft was
          // abandoned. Nothing new is signed for it.
          await this.set({ abandoned: true });
          throw new Stop({ kind: "abandoned" });
        }
      }
      this.failed(error);
    }
  }

  /** Signs the post once and publishes it. */
  async publish(): Promise<PublishResult> {
    for (;;) {
      this.checkAbort();
      const post = this.pending.post;
      if (post === null) {
        const manifest = this.pending.manifest;
        const signed = this.#o.session.signPost(
          draftOf(this.pending.blocks, this.pending.language),
          {
            ...(manifest !== null && { manifest: fromBase64(manifest.envelope) }),
            createdAt: this.now(),
          },
        );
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
      const answer = await this.#o.client.put("/posts/{post_id}", {
        path: { post_id: post.id },
        body: { post: post.envelope },
        ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
      });
      if (answer.ok) {
        return {
          kind: "published",
          pending: this.pending,
          postId: answer.data.post_id,
          publication: fromBase64(answer.data.publication),
        };
      }
      const error = answer.error;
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
      if (postStanding(error, first) === "not_published") await this.set({ post: null });
      // This copy is settled: only an earlier one may still arrive.
      else if (answered(error)) await this.set({ post });
      this.failed(error);
    }
  }
}

/**
 * Publishes `options.pending`, from wherever it stopped: uploads the
 * originals the provider does not hold, registers the manifest, publishes
 * the post. It first stores the value one revision on, so a second run or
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
    const all = images(run.pending.blocks);
    run.progress("uploading");
    // Each original once: a draft shows an original in one block.
    for (const image of all) await run.upload(image);
    if (all.length > 0) await run.register();
    return await run.publish();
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

/**
 * Gives up a pending post. It takes the value first (`abandoned`, one
 * revision on), so a run of `publishPost` on it sends nothing more and no
 * later run publishes it. Then, if a post was signed, it asks the hub for
 * it with the public `GET /posts/{post_id}`. A post the hub serves answers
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
 * answers `published`.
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
  if (post !== null) {
    const answer = await client.get("/posts/{post_id}", {
      path: { post_id: post.id },
      ...(signal !== undefined && { signal }),
    });
    if (answer.ok) return { kind: "published", postId: post.id };
    const error = answer.error;
    if (!(error instanceof ApiProblem && error.status === 404 && error.is("post_not_found"))) {
      return { kind: "retry", pending: left, error };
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
  return { kind: "abandoned" };
}
