// Stories over the hub's API (crates/modules/stories/README.md): publish a
// text or image story, delete one's own, read an account's live stories, and
// read which followed accounts have one. Every story this returns passed its
// checks first; one that fails is left out and counted, and one that ended
// by the viewer's clock is left out.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type components,
  knownCode,
  type StoryProblemCode,
  storyProblemCodes,
} from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import type { DraftImage, SignedStory, UnixSeconds, VerifiedStory, ViewerState } from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts } from "./directory.ts";
import { checkedHints, type HubHints } from "./download.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { headerSize, withinScanLimit } from "./imageHeader.ts";
import {
  type GrantProvider,
  type Halt,
  hubHalt,
  lostOriginals,
  OriginalUpload,
  type PublishOptions,
  refused,
  registerManifest,
  type UploadRefusalCode,
  type UploadState,
} from "./publish.ts";

/** A verified story with the hub's metadata for its media. */
export interface ShownStory {
  readonly story: VerifiedStory;
  /** Display hints from the hub, for an image story (storage section 11). */
  readonly displayHints: HubHints | null;
  /** Content ids the hub delisted, for an image story (storage section 16). */
  readonly delisted: readonly string[];
}

/**
 * An account's live stories that passed, newest first as the hub sent them,
 * and how many failed, were delisted, or are of a kind this version cannot
 * show.
 */
export type StoryList =
  | {
      readonly ok: true;
      readonly stories: readonly ShownStory[];
      readonly failed: number;
      readonly delisted: number;
      readonly unsupported: number;
    }
  | { readonly ok: false; readonly error: ApiError };

/**
 * Publishes `story`. Sending the same signed story again converges: the
 * hub answers with the record it signed the first time. On a lost answer,
 * send the same `story` again; after an `expired` refusal, sign anew.
 */
export async function publishStory(options: {
  readonly client: ApiClient;
  readonly story: SignedStory;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await sendStory(options.client, options.story, options.signal);
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/** The publication request of a text or an image story. */
function sendStory(client: ApiClient, story: SignedStory, signal: AbortSignal | undefined) {
  return client.put("/stories/{story_id}", {
    path: { story_id: story.storyIdText },
    body: story.body,
    ...(signal !== undefined && { signal }),
  });
}

/**
 * Deletes one of the caller's stories. The hub answers a story it deleted
 * before as it answers the first time, so a retry after a lost answer
 * succeeds.
 */
export async function deleteStory(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly storyId: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await options.client.delete("/stories/{story_id}", {
    path: { story_id: options.storyId },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/** Whether `id` is a string of hex digits. */
function isHexString(id: unknown): id is string {
  return typeof id === "string" && /^[0-9a-fA-F]+$/.test(id);
}

/**
 * Reads the live stories of `account` (hex) and verifies each with
 * `viewer` against the directory answers the hub served beside them
 * (stories protocol section 9). If `viewer` has not pinned the account's
 * root key, it is pinned first from the hub's signed statement; one that
 * does not verify pins nothing, and the stories fail. A story whose
 * entry names another id, or that repeats an id, fails. A story that
 * ended by the viewer's clock (`expired`) is left out and not counted:
 * the hub lists a story until its end by its own clock, and the viewer
 * stops 300 seconds before it by its own. Store `viewer` afterwards: the
 * call can advance its floor and add keys, pins and evidence.
 *
 * A delisted image story is withheld and counted in `delisted`, not in
 * `failed`: the caller can tell "taken down" from "could not be checked".
 * So is a story whose one block this version cannot show, in `unsupported`:
 * the client core reads the block only after the signature verified
 * (section 9, steps 6 and 7).
 */
export async function readAccountStories(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly account: string;
  readonly signal?: AbortSignal;
}): Promise<StoryList> {
  const { client, viewer } = options;
  const signal = options.signal !== undefined && { signal: options.signal };
  const answer = await client.get("/stories/by-account/{account}", {
    path: { account: options.account },
    ...signal,
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const list = answer.data;
  const account = fromHex(options.account);
  addCertificates(viewer, list.directory.hub_key_certificates);
  if (list.stories.length > 0) {
    const error = await pinAccounts(client, viewer, [options.account], options.signal);
    // An abort is the caller's answer, not stories that failed.
    if (error?.kind === "network" && error.aborted) return { ok: false, error };
  }
  return checkWithPins(client, viewer, options.signal, (wrong) =>
    checkStories(viewer, account, list, (error) => wrong(options.account, error)),
  );
}

function checkStories(
  viewer: ViewerState,
  account: Uint8Array,
  list: components["schemas"]["StoryPage"],
  wrong: (error: unknown) => void,
): StoryList {
  const stories: ShownStory[] = [];
  const seen = new Set<string>();
  let failed = 0;
  let delistedCount = 0;
  let unsupported = 0;
  let standings: Uint8Array[] | undefined;
  for (const entry of list.stories) {
    try {
      if (seen.has(entry.story_id)) throw new Error("a repeated story");
      seen.add(entry.story_id);
      standings ??= list.directory.key_standings.map(fromBase64);
      const story = viewer.verifyStory({
        record: fromBase64(entry.publication),
        story: fromBase64(entry.story),
        ...(entry.manifest != null && { manifest: fromBase64(entry.manifest) }),
        standings,
        requestedAccount: account,
      });
      if (story.storyIdText !== entry.story_id) throw new Error("another story id");
      // Withhold a delisted image story and count it apart.
      const { content } = story;
      if (content.kind === "image") {
        const rawDelisted: unknown = entry.delisted;
        if (!Array.isArray(rawDelisted) || !rawDelisted.every((id) => typeof id === "string")) {
          failed++;
          continue;
        }
        const original = content.imageOriginal;
        if (rawDelisted.some((id: string) => id.toLowerCase() === original)) {
          delistedCount++;
          continue;
        }
      }
      let displayHints: HubHints | null = null;
      if (content.kind === "image") {
        const raw: unknown = entry.display_hints;
        if (Array.isArray(raw)) {
          const match = raw.find(
            (h) => h != null && typeof h === "object" && h.original === content.imageOriginal,
          );
          if (match != null) displayHints = checkedHints(match);
        }
      }
      stories.push(
        Object.freeze({
          story,
          displayHints,
          delisted: Object.freeze(
            Array.isArray(entry.delisted) ? entry.delisted.filter(isHexString) : [],
          ),
        }),
      );
    } catch (error: unknown) {
      const code = error instanceof CryptoError ? error.code : null;
      if (code === "unsupported_block") unsupported++;
      else if (code !== "expired") failed++;
      wrong(error);
    }
  }
  return {
    ok: true,
    stories: Object.freeze(stories),
    failed,
    delisted: delistedCount,
    unsupported,
  };
}

/** A followed account with a live story, as the hub names it (stories protocol section 15). */
export type FollowedStory = {
  /** Hex. */
  readonly account: string;
  /** Hex: the id of the account's newest live story. */
  readonly newestStoryId: string;
};

/**
 * Reads which accounts the caller follows have a live story, newest story
 * first, in the hub's order, which this keeps. The request is signed as the
 * caller's. The answer is a hint and holds no story: nothing in it is
 * signed, so show an account's stories only after `readAccountStories`
 * verified them.
 */
export async function readFollowedStories(options: {
  readonly client: ApiClient;
  readonly signal?: AbortSignal;
}): Promise<
  | { readonly ok: true; readonly accounts: readonly FollowedStory[] }
  | { readonly ok: false; readonly error: ApiError }
> {
  const answer = await options.client.get("/stories/following", {
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const accounts = answer.data.accounts.map(
    (entry): FollowedStory =>
      Object.freeze({ account: entry.account, newestStoryId: entry.newest_story_id }),
  );
  return { ok: true, accounts: Object.freeze(accounts) };
}

/** The aspect ratio code of 9:16, the one a story takes (stories protocol section 7.2). */
const STORY_RATIO = 4;

/** How long a story is live from its publication, in seconds (stories protocol section 8.1). */
const STORY_LIFETIME = 86400;

/** How far a clock may be from the hub's, in seconds (stories protocol section 8.1). */
const MAX_SKEW = 300;

/**
 * What a retry of one image story needs. The app's story composer owns it:
 * it holds the latest one in memory and passes it back with the same image
 * and options, one call at a time. While `story` is null, a draft the
 * person changed starts without one. Once `story` is set, the next call
 * sends that story as it was signed, whatever the options say by then, and
 * a call without this value can publish a second story.
 */
export interface ImageStoryResumable {
  /** Of the original, hex. A value of another image is ignored. */
  readonly contentId: string;
  /** The device key that signs, hex. A value of another key is ignored. */
  readonly signer: string;
  readonly upload: UploadState;
  /** The provider of the latest grant. */
  readonly provider: GrantProvider | null;
  readonly manifest: {
    readonly id: string;
    readonly envelope: string;
    readonly registered: boolean;
  } | null;
  /**
   * The signed story, until an answer proves that the hub did not publish
   * it. While it is set, nothing else is signed in its place.
   */
  readonly story: { readonly signed: SignedStory; readonly createdAt: UnixSeconds } | null;
}

/**
 * Why an image story was refused: a fault of the draft (`ErrorCode`), or a
 * code of the upload, the registration or the publication. A picture that
 * is not 9:16 is `aspect_mismatch`, one that is no image of its type
 * `image_malformed`, whether this package or the hub found it.
 */
export type ImageStoryRefusalCode = ErrorCode | UploadRefusalCode | StoryProblemCode;

export type ImageStoryResult =
  /** The hub published the story. `publication` is the record it signed. */
  | {
      readonly kind: "published";
      readonly storyId: string;
      readonly publication: Uint8Array;
    }
  /** Not published by this call, see `Halt`. Pass `resumable` to the next call. */
  | (Halt<ImageStoryRefusalCode> & { readonly resumable: ImageStoryResumable });

export interface ImageStoryOptions
  extends Pick<PublishOptions, "crypto" | "session" | "client" | "fetch" | "clock" | "signal"> {
  readonly image: DraftImage;
  /**
   * The bytes of the original, upright: a JPEG whose orientation tag turns
   * it by a quarter does not have the size `image` states.
   */
  readonly bytes: () => Promise<Uint8Array | Pick<Blob, "arrayBuffer">>;
  readonly language?: string;
  readonly paidPartnership?: boolean;
  /** What the call before returned. Its signed story, if set, goes out as it is. */
  readonly resumable?: ImageStoryResumable;
}

/**
 * Publishes an image story: uploads the original, registers its expiring
 * manifest, which waits for the hub's scan, and publishes the story, or
 * says why not. It never waits: `retry` names the seconds. The README
 * ("Stories") states the time rule and what a retry sends again.
 */
export async function publishImageStory(options: ImageStoryOptions): Promise<ImageStoryResult> {
  const { crypto, session, client, clock, image, language, paidPartnership, signal } = options;
  const contentId = toHex(image.contentId);
  const signer = toHex(session.deviceKeyId);
  const earlier = options.resumable;
  let state: ImageStoryResumable =
    earlier?.contentId === contentId && earlier.signer === signer
      ? earlier
      : {
          contentId,
          signer,
          upload: { step: "needs_grant", altered: 0 },
          provider: null,
          manifest: null,
          story: null,
        };
  const set = (next: Partial<ImageStoryResumable>) => {
    state = Object.freeze({ ...state, ...next });
  };
  const end = (halt: Halt<ImageStoryRefusalCode>): ImageStoryResult => ({
    ...halt,
    resumable: state,
  });

  // A run signs anew once and uploads again once, so it ends.
  let renewed = false;
  let uploadedAgain = false;
  /** Gives up what was signed: null to sign anew in this run, or the end of the run. */
  const renew = (): ImageStoryResult | null => {
    set({ manifest: null, story: null });
    if (renewed) return end(refused("expired"));
    renewed = true;
    return null;
  };
  /** After a failed registration or publication: null to go on from the new state. */
  const failed = (error: ApiError): ImageStoryResult | null => {
    if (lostOriginals(error).length > 0 && !uploadedAgain) {
      uploadedAgain = true;
      set({ upload: { step: "needs_grant", altered: 0 } });
      return null;
    }
    // A story of a day ago may have been published by a copy whose answer
    // was lost, and have ended since: the hub answers that with `expired` too.
    // The device's clock may have been ahead of the hub's when it signed and
    // be behind it now.
    const ended =
      state.story !== null && clock() >= state.story.createdAt + STORY_LIFETIME - 2 * MAX_SKEW;
    if (isExpired(error) && !ended) return renew();
    const halt = hubHalt(error, storyProblemCodes);
    if (halt.kind === "refused" && (state.story === null || provesUnpublished(error))) {
      set({ manifest: null, story: null });
      // The account uploads to another provider now, which does not hold the picture.
      if (error instanceof ApiProblem && error.is("unsupported_location")) {
        set({ upload: { step: "needs_grant", altered: 0 }, provider: null });
        if (!uploadedAgain) {
          uploadedAgain = true;
          return null;
        }
      }
    }
    return end(halt);
  };

  if (image.aspectRatio !== STORY_RATIO) return end(refused("aspect_mismatch", [contentId]));
  const fault = crypto.checkPostDraft({
    blocks: [{ kind: "image", image }],
    ...(language !== undefined && { language }),
  });
  if (fault !== null) return end(refused(fault.code));
  let bytes: Uint8Array | null = null;
  if (state.upload.step !== "held") {
    const given = await options.bytes();
    bytes = new Uint8Array(given instanceof Uint8Array ? given : await given.arrayBuffer());
    const header = headerSize(bytes, image.mediaType);
    if (header === null) return end(refused("image_malformed", [contentId]));
    if (!withinScanLimit(header)) return end(refused("image_over_limit", [contentId]));
    if (header.width !== image.width || header.height !== image.height) {
      return end(refused("aspect_mismatch", [contentId]));
    }
  }
  const upload = new OriginalUpload({
    ...options,
    contentId,
    size: image.size,
    mediaType: image.mediaType,
    // Not read yet if an earlier call uploaded them and the provider lost them since.
    bytes: async () => bytes ?? options.bytes(),
    state: () => state.upload,
    setState: async (next) => set({ upload: next }),
    provider: () => state.provider,
    // A manifest names the provider of its grant.
    setProvider: async (provider) =>
      set({ provider, ...(provider.id !== state.provider?.id && { manifest: null }) }),
  });

  for (;;) {
    const halt = await upload.run();
    if (halt !== null) return end(halt);
    let manifest = state.manifest;
    if (manifest === null) {
      if (state.provider === null) return end(refused("unexpected"));
      const signed = session.signStoryManifest(image, fromHex(state.provider.id), clock());
      const envelope = toBase64Url(signed.envelope);
      manifest = { id: signed.manifestIdText, envelope, registered: false };
      set({ manifest });
    }
    if (!manifest.registered) {
      const answer = await registerManifest(client, manifest, signal);
      if (!answer.ok) {
        const result = failed(answer.error);
        if (result !== null) return result;
        continue;
      }
      set({ manifest: { ...manifest, registered: true } });
    }
    let story = state.story;
    if (story === null) {
      const createdAt = clock();
      try {
        const signed = session.signImageStory(image, fromBase64(manifest.envelope), {
          ...(language !== undefined && { language }),
          ...(paidPartnership !== undefined && { paidPartnership }),
          createdAt,
        });
        story = { signed, createdAt };
        set({ story });
      } catch (error: unknown) {
        // The manifest is too old for a story signed now.
        if (!(error instanceof CryptoError && error.code === "expired")) throw error;
        const result = renew();
        if (result !== null) return result;
        continue;
      }
    }
    const answer = await sendStory(client, story.signed, signal);
    if (answer.ok) {
      const publication = fromBase64(answer.data.publication);
      return { kind: "published", storyId: story.signed.storyIdText, publication };
    }
    const result = failed(answer.error);
    if (result !== null) return result;
  }
}

/** Whether the hub found the manifest or the story too old, not the request (401). */
function isExpired(error: ApiError): boolean {
  return error instanceof ApiProblem && error.status === 422 && error.is("expired");
}

/**
 * Whether a refused publication proves that the hub never published the
 * story. A code this version does not know proves nothing. The hub answers a story it published from its record before every check
 * of the content and the manifest (stories module README, "Publishing").
 */
function provesUnpublished(error: ApiError): boolean {
  if (!(error instanceof ApiProblem) || ![400, 409, 422].includes(error.status)) return false;
  const code = knownCode(error, storyProblemCodes);
  return code !== null && code !== "story_deleted" && code !== "expired";
}
