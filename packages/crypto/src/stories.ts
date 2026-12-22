// Stories over the hub's API (crates/modules/stories/README.md): publish a
// text or image story, delete one's own, read an account's live stories, and
// read which followed accounts have one. Every story this returns passed its
// checks first; one that fails is left out and counted, and one that ended
// by the viewer's clock is left out.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type FetchFunction,
  knownCode,
  type MediaProblemCode,
  mediaProblemCodes,
  type StoryProblemCode,
  storyProblemCodes,
} from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import type {
  Clock,
  DraftImage,
  Session,
  SignedStory,
  VerifiedStory,
  ViewerState,
  WhitespaceCrypto,
} from "./core.ts";
import { checkedHints, type HubHints } from "./download.ts";
import { CryptoError } from "./errors.ts";
import { headerSize, withinScanLimit } from "./imageHeader.ts";
import {
  DEFAULT_WAIT,
  isSafeAddress,
  type LocalCode,
  type ProviderCode,
  providerCode,
  providerRequest,
  type RetryReason,
  retryAfter,
} from "./publish.ts";

/** A verified story with the hub's metadata for its media. */
export interface ShownStory {
  readonly story: VerifiedStory;
  /** Display hints from the hub, for an image story (storage section 11). */
  readonly displayHints: HubHints | null;
  /** Content ids the hub delisted, for an image story (storage section 16). */
  readonly delisted: readonly string[];
}

/** An account's live stories that passed, newest first as the hub sent them, and how many failed and how many delisted. */
export type StoryList =
  | {
      readonly ok: true;
      readonly stories: readonly ShownStory[];
      readonly failed: number;
      readonly delisted: number;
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
  const answer = await options.client.put("/stories/{story_id}", {
    path: { story_id: options.story.storyIdText },
    body: options.story.body,
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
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
  for (const certificate of list.directory.hub_key_certificates) {
    try {
      viewer.addHubKeyCertificate(fromBase64(certificate));
    } catch {
      // A certificate that does not verify adds nothing; the stories it
      // would have covered then fail on their own.
    }
  }
  if (list.stories.length > 0 && viewer.pinnedRootKey(account) === null) {
    const statement = await client.get("/directory/accounts/{account}/root-key", {
      path: { account: options.account },
      ...signal,
    });
    if (statement.ok) {
      try {
        viewer.pinRootKey(account, fromBase64(statement.data.statement));
      } catch {
        // Nothing pinned: the stories fail on their own.
      }
    } else if (statement.error.kind === "network" && statement.error.aborted) {
      // An abort is the caller's answer, not stories that failed.
      return { ok: false, error: statement.error };
    }
  }
  const stories: ShownStory[] = [];
  const seen = new Set<string>();
  let failed = 0;
  let delistedCount = 0;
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
      if (!(error instanceof CryptoError && error.code === "expired")) failed++;
    }
  }
  return { ok: true, stories: Object.freeze(stories), failed, delisted: delistedCount };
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

// --- Image story publishing ---

/** The role code of an original (storage protocol section 7.2). */
const ORIGINAL = 1;

/**
 * Uploads the provider answered `size_mismatch` or `hash_mismatch` for
 * before the run gives up: the bytes matched here, so something on the way
 * changes them.
 */
const MAX_ALTERED = 3;

/** Upload rounds of `grant_in_use` then `404` before a new grant. */
const MAX_ROUNDS = 3;

/**
 * Everything a retry of an image story publication needs. The app's story
 * composer owns it, and passes it back on the next call. Plain JSON.
 */
export interface ImageStoryResumable {
  readonly format: 1;
  readonly contentId: string;
  readonly size: number;
  readonly mediaType: string;
  readonly provider: { readonly id: string; readonly baseUrl: string } | null;
  readonly held: boolean;
  readonly manifest: {
    readonly envelope: string;
    readonly id: string;
    readonly registered: boolean;
  } | null;
  readonly story: { readonly envelope: string; readonly id: string } | null;
  readonly retried: boolean;
}

/** A refusal code the app can put a sentence to. */
export type ImageStoryRefusalCode =
  | "wrong_ratio"
  | LocalCode
  | ProviderCode
  | MediaProblemCode
  | StoryProblemCode;

export type ImageStoryResult =
  /** The hub published the story. */
  | {
      readonly kind: "published";
      readonly storyId: string;
      readonly publication: Uint8Array;
      readonly resumable: ImageStoryResumable;
    }
  /** Run again with `resumable` after `after` seconds if set. */
  | {
      readonly kind: "retry";
      readonly reason: RetryReason;
      readonly after: number | null;
      readonly resumable: ImageStoryResumable;
    }
  /** The person or the app must change something. */
  | {
      readonly kind: "refused";
      readonly code: ImageStoryRefusalCode;
      readonly objects: readonly string[];
    }
  /** The signal aborted the run. */
  | { readonly kind: "aborted"; readonly resumable: ImageStoryResumable };

export interface ImageStoryOptions {
  readonly crypto: WhitespaceCrypto;
  readonly session: Session;
  readonly client: ApiClient;
  /** The `fetch` for the provider. Defaults to `globalThis.fetch`. */
  readonly fetch?: FetchFunction;
  readonly clock: Clock;
  readonly image: DraftImage;
  /** The image bytes, as the app prepared them. */
  readonly bytes: () => Promise<Uint8Array | Blob>;
  readonly language?: string;
  readonly paidPartnership?: boolean;
  readonly signal?: AbortSignal;
  /** A resumable from a previous attempt. */
  readonly resumable?: ImageStoryResumable;
}

/**
 * Publishes an image story: uploads the original to the hub's hosted
 * provider, registers an expiring manifest, and publishes the story, or
 * says why not. Calling it again with the returned `resumable` after any
 * failure brings the same story to published without a second upload of
 * bytes the provider already holds and without a second story. The manifest
 * is signed only after the upload, so that only registration, scan and
 * publication fall inside the 300-second window. When the hub answers
 * `expired`, a fresh manifest and story are signed and tried once more. An
 * `AbortSignal` ends the road between steps.
 */
export async function publishImageStory(options: ImageStoryOptions): Promise<ImageStoryResult> {
  const { crypto, session, client, clock, image, signal } = options;
  const fetchImpl: FetchFunction =
    options.fetch ?? ((input, init) => globalThis.fetch(input, init));
  const contentIdHex = toHex(image.contentId);

  // The state: either restored from a resumable, or fresh.
  let state: ImageStoryResumable = options.resumable ?? {
    format: 1,
    contentId: contentIdHex,
    size: image.size,
    mediaType: image.mediaType,
    provider: null,
    held: false,
    manifest: null,
    story: null,
    retried: false,
  };
  const update = (next: Partial<ImageStoryResumable>) => {
    state = Object.freeze({ ...state, ...next });
  };

  const aborted = () => signal?.aborted === true;
  const checkAbort = (): ImageStoryResult | null =>
    aborted() ? { kind: "aborted", resumable: state } : null;
  const retry = (reason: RetryReason, after: number | null = null): ImageStoryResult => ({
    kind: "retry",
    reason,
    after,
    resumable: state,
  });
  const refuse = (
    code: ImageStoryRefusalCode,
    objects: readonly string[] = [],
  ): ImageStoryResult => ({ kind: "refused", code, objects: Object.freeze([...objects]) });

  // Classify a hub error by the same rule as the post road.
  const hubFailed = (error: ApiError): ImageStoryResult => {
    switch (error.kind) {
      case "network":
        return error.aborted ? { kind: "aborted", resumable: state } : retry("network");
      case "problem": {
        const data = error.read();
        if (error.is("rate_limited")) return retry("rate_limited", retryAfter(data.headers));
        if (
          error.status >= 500 ||
          error.is("unavailable") ||
          error.is("busy") ||
          error.is("hub_key_unusable")
        ) {
          return retry("unavailable", retryAfter(data.headers));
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
        const code =
          knownCode(error, mediaProblemCodes) ??
          knownCode(error, storyProblemCodes) ??
          "unexpected";
        return refuse(code, data.objects ?? []);
      }
      case "response":
        if (error.status >= 500) return retry("unavailable", DEFAULT_WAIT);
        return refuse("unexpected");
      default:
        return refuse("unexpected");
    }
  };

  // --- Pre-checks before any request ---
  if (image.aspectRatio !== 4) return refuse("wrong_ratio");
  if (image.width * 16 !== image.height * 9) return refuse("wrong_ratio");
  if (!withinScanLimit({ width: image.width, height: image.height })) {
    return refuse("over_limit", [contentIdHex]);
  }

  // --- Read and check the bytes ---
  let imageBytes: Uint8Array<ArrayBuffer> | undefined;
  const readBytes = async (): Promise<Uint8Array<ArrayBuffer>> => {
    if (imageBytes !== undefined) return imageBytes;
    const given = await options.bytes();
    const bytes: Uint8Array<ArrayBuffer> =
      given instanceof Uint8Array
        ? new Uint8Array(given)
        : new Uint8Array(await given.arrayBuffer());
    if (bytes.length !== image.size || crypto.contentIdText(bytes) !== contentIdHex) {
      throw new StoryStop(refuse("bytes_changed", [contentIdHex]));
    }
    const header = headerSize(bytes, image.mediaType);
    if (header === null || header.width * 16 !== header.height * 9) {
      throw new StoryStop(refuse("wrong_ratio", [contentIdHex]));
    }
    if (!withinScanLimit(header)) {
      throw new StoryStop(refuse("over_limit", [contentIdHex]));
    }
    imageBytes = bytes;
    return bytes;
  };

  try {
    // --- Upload ---
    if (!state.held) {
      const abort = checkAbort();
      if (abort !== null) return abort;
      const uploadResult = await uploadOriginal(
        state,
        update,
        image,
        contentIdHex,
        readBytes,
        client,
        fetchImpl,
        clock,
        crypto,
        signal,
        retry,
        refuse,
        hubFailed,
      );
      if (uploadResult !== null) return uploadResult;
    }

    // Registration, signing and publishing, tried once more on `expired`.
    for (let attempt = 0; attempt < 2; attempt += 1) {
      // --- Sign the manifest after the upload ---
      if (state.manifest === null) {
        const provider = state.provider;
        if (provider === null) return refuse("unexpected");
        const signed = session.signStoryManifest(image, fromHex(provider.id), clock());
        update({
          manifest: Object.freeze({
            envelope: toBase64Url(signed.envelope),
            id: signed.manifestIdText,
            registered: false,
          }),
        });
      }

      // --- Register the manifest ---
      if (!state.manifest?.registered) {
        const abort = checkAbort();
        if (abort !== null) return abort;
        const manifest = state.manifest;
        if (manifest === null) return refuse("unexpected");
        const regAnswer = await client.put("/media/manifests/{manifest_id}", {
          path: { manifest_id: manifest.id },
          body: { manifest: manifest.envelope },
          ...(signal !== undefined && { signal }),
        });
        if (!regAnswer.ok) return hubFailed(regAnswer.error);
        update({ manifest: Object.freeze({ ...manifest, registered: true }) });
      }

      // --- Sign the story at the moment of sending ---
      if (state.story === null) {
        const manifest = state.manifest;
        if (manifest === null) return refuse("unexpected");
        const storyOpts: {
          language?: string;
          paidPartnership?: boolean;
          createdAt: ReturnType<Clock>;
        } = { createdAt: clock() };
        if (options.language !== undefined) storyOpts.language = options.language;
        if (options.paidPartnership !== undefined)
          storyOpts.paidPartnership = options.paidPartnership;
        const signed = session.signImageStory(image, fromBase64(manifest.envelope), storyOpts);
        update({
          story: Object.freeze({
            envelope: toBase64Url(signed.envelope),
            id: signed.storyIdText,
          }),
        });
      }

      // --- Publish ---
      {
        const abort = checkAbort();
        if (abort !== null) return abort;
        const story = state.story;
        if (story === null) return refuse("unexpected");
        const pubAnswer = await client.put("/stories/{story_id}", {
          path: { story_id: story.id },
          body: { story: story.envelope },
          ...(signal !== undefined && { signal }),
        });
        if (pubAnswer.ok) {
          return {
            kind: "published",
            storyId: pubAnswer.data.story_id,
            publication: fromBase64(pubAnswer.data.publication),
            resumable: state,
          };
        }
        const error = pubAnswer.error;
        if (error instanceof ApiProblem && error.is("expired") && !state.retried) {
          update({ manifest: null, story: null, retried: true });
          continue;
        }
        return hubFailed(error);
      }
    }

    return refuse("expired");
  } catch (error: unknown) {
    if (error instanceof StoryStop) return error.result;
    if (error instanceof CryptoError) return refuse("unexpected");
    throw error;
  }
}

class StoryStop {
  readonly result: ImageStoryResult;
  constructor(result: ImageStoryResult) {
    this.result = result;
  }
}

/** Brings the original to `held` at the provider, or returns a result. */
async function uploadOriginal(
  state: ImageStoryResumable,
  update: (next: Partial<ImageStoryResumable>) => void,
  image: DraftImage,
  contentIdHex: string,
  readBytes: () => Promise<Uint8Array<ArrayBuffer>>,
  client: ApiClient,
  fetchImpl: FetchFunction,
  clock: Clock,
  crypto: WhitespaceCrypto,
  signal: AbortSignal | undefined,
  retry: (reason: RetryReason, after?: number | null) => ImageStoryResult,
  refuse: (code: ImageStoryRefusalCode, objects?: readonly string[]) => ImageStoryResult,
  hubFailed: (error: ApiError) => ImageStoryResult,
): Promise<ImageStoryResult | null> {
  let grantUsed = false;
  let regranted = false;
  let altered = 0;
  let rounds = 0;
  let grant: { token: string; id: string; expiresAt: number } | null = null;
  let sent = false;

  const providerFetch = async (url: string, init: RequestInit): Promise<Response | null> => {
    if (signal?.aborted) return null;
    try {
      return await fetchImpl(url, {
        ...providerRequest,
        ...init,
        ...(signal !== undefined && { signal }),
      });
    } catch {
      if (signal?.aborted) return null;
      return null;
    }
  };

  const holds = async (): Promise<boolean | null> => {
    const base = state.provider?.baseUrl ?? "";
    const response = await providerFetch(`${base}/v1/objects/${contentIdHex}`, { method: "HEAD" });
    if (response === null) return null;
    if (response.status === 200) return true;
    if (response.status === 404) return false;
    if (response.status === 429)
      return retry("rate_limited", retryAfter(response.headers)) as never;
    if (response.status === 503) return retry("unavailable", retryAfter(response.headers)) as never;
    return null;
  };

  for (;;) {
    if (signal?.aborted === true) return { kind: "aborted", resumable: state };

    // Get a grant if needed.
    if (grant === null) {
      if (grantUsed) {
        if (regranted) return refuse("unexpected", [contentIdHex]);
        regranted = true;
      }
      const code = crypto.mediaTypeCode(image.mediaType);
      if (code === null) return refuse("unknown_media_type", [contentIdHex]);
      const answer = await client.post("/media/grants", {
        body: { content_id: contentIdHex, size: image.size, media_type: code, role: ORIGINAL },
        ...(signal !== undefined && { signal }),
      });
      if (!answer.ok) return hubFailed(answer.error);
      grantUsed = true;
      const data = answer.data;
      if (!isSafeAddress(data.base_url)) return refuse("unsafe_address");
      const providerInfo = { id: data.provider_id, baseUrl: data.base_url };
      update({ provider: Object.freeze(providerInfo) });
      if (data.expires_at <= clock()) return refuse("device_clock", [contentIdHex]);
      grant = { token: data.grant, id: data.grant_id, expiresAt: data.expires_at };
      sent = false;
      rounds = 0;
    }

    // Check expiry.
    if (grant.expiresAt <= clock()) {
      grant = null;
      continue;
    }

    // If we sent before, check HEAD first.
    if (sent) {
      const held = await holds();
      if (held === true) {
        update({ held: true });
        return null;
      }
      if (held === null) return retry("network");
    }

    // Upload.
    const bytes = await readBytes();
    sent = true;
    const base = state.provider?.baseUrl ?? "";
    const response = await providerFetch(`${base}/v1/uploads`, {
      method: "POST",
      headers: { "Whitespace-Grant": grant.token, "Content-Type": "application/octet-stream" },
      body: bytes,
    });

    if (response === null) {
      const held = await holds();
      if (held === true) {
        update({ held: true });
        return null;
      }
      return retry("network");
    }

    if (response.status === 204) {
      update({ held: true });
      return null;
    }

    const pCode = await providerCode(response);
    switch (pCode) {
      case "grant_in_use": {
        const held = await holds();
        if (held === true) {
          update({ held: true });
          return null;
        }
        if (held === null) return retry("network");
        rounds += 1;
        if (rounds >= MAX_ROUNDS) {
          grant = null;
          continue;
        }
        return retry("upload_running", DEFAULT_WAIT);
      }
      case "rate_limited":
      case "unavailable": {
        const left = Math.max(1, grant.expiresAt - clock());
        const wait = Math.min(retryAfter(response.headers), left);
        return retry(pCode === "rate_limited" ? "rate_limited" : "unavailable", wait);
      }
      case "reservation_lost":
      case "provider_failure":
      case "request_timeout":
        return retry("unavailable", DEFAULT_WAIT);
      case "size_mismatch":
      case "hash_mismatch": {
        altered += 1;
        if (altered >= MAX_ALTERED) return refuse("bytes_altered", [contentIdHex]);
        return retry("unexpected");
      }
      case "delisted":
      case "account_not_served":
      case "too_large":
      case "unknown_media_type":
        return refuse(pCode, [contentIdHex]);
      default:
        if (response.status >= 500) return retry("unavailable", retryAfter(response.headers));
        grant = null;
    }
  }
}
