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

/** The wait, in seconds, when an answer asks for one and names none. */
const DEFAULT_WAIT = 5;

/** The longest wait this module passes on from a `Retry-After`. */
const MAX_WAIT = 300;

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

/** Where one original stands. */
export type UploadState =
  /** No grant yet, or the last one is spent. */
  | { readonly step: "needs_grant" }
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
    }
  /** The provider holds the object. */
  | { readonly step: "held" };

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
  /**
   * The signed manifest, once signed. `registered` is true once the hub
   * accepted it. Until then the hub may or may not have it.
   */
  readonly manifest: {
    readonly envelope: string;
    readonly id: string;
    readonly registered: boolean;
  } | null;
  /**
   * The signed post, from its signing until an answer proves that the hub
   * holds no copy of it and never will (`postAnswers`). While it is set the
   * hub may have published it, so nothing else is signed in its place.
   */
  readonly post: { readonly envelope: string; readonly id: string } | null;
  /** Manifests this value signed and gave up, for `abandonPost` to delete. */
  readonly retired: readonly string[];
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
  for (const image of images(blocks)) uploads[image.contentId] = { step: "needs_grant" };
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
    uploads[id] = pending.uploads[id] ?? { step: "needs_grant" };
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

function retire(pending: PendingPost): readonly string[] {
  return pending.manifest === null
    ? pending.retired
    : Object.freeze([...pending.retired, pending.manifest.id]);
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
  | "unexpected";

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

export interface PublishOptions {
  readonly crypto: WhitespaceCrypto;
  /** The session of the account that publishes. It signs the manifest and the post. */
  readonly session: Session;
  /** A client of the hub that signs with `session`. */
  readonly client: ApiClient;
  /** The `fetch` for the provider. Defaults to `globalThis.fetch`. */
  readonly fetch?: FetchFunction;
  /** The device clock, for signing and for grant expiry. */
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
export type PostStanding = "published" | "not_published" | "unknown";

/** `PostStanding` of a refusal of a later copy, for each code of the posts module. */
export const postAnswers: Readonly<Record<PostProblemCode, PostStanding>> = Object.freeze({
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
export function postStanding(error: ApiError, first: boolean): PostStanding {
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
      // A refused request signature (401) comes before every check.
      // The body limit reads only the bytes. A refused request signature
      // comes before every check.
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

/** Seconds from `Retry-After`, bounded, or `DEFAULT_WAIT`. */
function retryAfter(headers: Headers | null): number {
  const value = headers?.get("retry-after");
  const seconds =
    value !== null && value !== undefined && /^\d+$/.test(value) ? Number(value) : NaN;
  return Number.isFinite(seconds) ? Math.min(Math.max(seconds, 1), MAX_WAIT) : DEFAULT_WAIT;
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

/** A run of `publishPost`, with the value it advances. */
class Run {
  pending: PendingPost;
  readonly #o: PublishOptions;
  readonly #fetch: FetchFunction;
  /** Registration refusals that reset uploads in this run, to stop a loop. */
  #resets = 0;
  /** Content ids for which this run asked the hub for a grant. */
  readonly #granted = new Set<string>();
  /** Content ids for which this run replaced a grant it found spent. */
  readonly #regranted = new Set<string>();
  /** Whether a copy of `pending.post` may have been sent before the next one. */
  #postSent = true;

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

  /** A provider request. A rejected `fetch` is null, an abort stops the run. */
  async provider(url: string, init: RequestInit): Promise<Response | null> {
    this.checkAbort();
    const signal = this.#o.signal;
    try {
      return await this.#fetch(url, {
        ...providerRequest,
        ...init,
        ...(signal !== undefined && { signal }),
      });
    } catch {
      this.checkAbort();
      return null;
    }
  }

  /** Deletes the manifests this value gave up. A deleted or unknown one is gone. */
  async deleteRetired(): Promise<void> {
    for (const id of this.pending.retired) {
      this.checkAbort();
      const answer = await this.#o.client.delete("/media/manifests/{manifest_id}", {
        path: { manifest_id: id },
        ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
      });
      if (
        !answer.ok &&
        !(answer.error instanceof ApiProblem && answer.error.is("manifest_not_found"))
      ) {
        this.failed(answer.error);
      }
      await this.set({
        retired: Object.freeze(this.pending.retired.filter((other) => other !== id)),
      });
    }
  }

  /** Brings one original to `held`. */
  async upload(image: PendingImage): Promise<void> {
    const id = image.contentId;
    for (;;) {
      this.checkAbort();
      const state = this.pending.uploads[id] ?? { step: "needs_grant" };
      if (state.step === "held") return;
      if (state.step === "needs_grant") {
        await this.grant(image);
        continue;
      }
      if (state.expiresAt <= this.now()) {
        // The grant's expiry is by the hub clock. A grant this run just got
        // that looks expired means the device clock runs ahead of the hub's
        // by more than the grant's lifetime: a new grant would look the same.
        if (this.#granted.has(id)) this.refuse("device_clock", [id]);
        // The provider refuses an upload under an expired grant; a new one
        // costs one round trip to the hub (binding section 5.5).
        await this.setUpload(id, { step: "needs_grant" });
        continue;
      }
      await this.send(image, state);
    }
  }

  async grant(image: PendingImage): Promise<void> {
    const id = image.contentId;
    // One grant per original and run, and one more to replace a grant that
    // the provider refused or that expired (binding section 5.5, step 4).
    if (this.#granted.has(id)) {
      if (this.#regranted.has(id)) this.refuse("unexpected", [id]);
      this.#regranted.add(id);
    }
    const code = this.#o.crypto.mediaTypeCode(image.mediaType);
    if (code === null) this.refuse("unknown_media_type", [id]);
    this.checkAbort();
    const answer = await this.#o.client.post("/media/grants", {
      body: { content_id: id, size: image.size, media_type: code, role: ORIGINAL },
      ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
    });
    if (!answer.ok) this.failed(answer.error);
    this.#granted.add(id);
    const grant = answer.data;
    if (!isSafeAddress(grant.base_url)) this.refuse("unsafe_address");
    const provider = this.pending.provider;
    if (
      provider === null ||
      provider.id !== grant.provider_id ||
      provider.baseUrl !== grant.base_url
    ) {
      // A manifest names the provider of its grants. If the hub moved to
      // another provider, a manifest signed for the old one is given up.
      const moved = provider !== null && provider.id !== grant.provider_id;
      await this.set({
        provider: Object.freeze({ id: grant.provider_id, baseUrl: grant.base_url }),
        ...(moved && { manifest: null, retired: retire(this.pending) }),
      });
    }
    await this.setUpload(id, {
      step: "granted",
      grant: grant.grant,
      grantId: grant.grant_id,
      expiresAt: grant.expires_at,
      sent: false,
      rounds: 0,
    });
  }

  objectUrl(contentId: string): string {
    return `${this.pending.provider?.baseUrl ?? ""}/v1/objects/${contentId}`;
  }

  /** Whether the provider serves the object: true, false, or null for no usable answer. */
  async holds(contentId: string): Promise<boolean | null> {
    const response = await this.provider(this.objectUrl(contentId), { method: "HEAD" });
    if (response === null) return null;
    if (response.status === 200) return true;
    if (response.status === 404) return false;
    return null;
  }

  /** A copy of the original's bytes, checked against the draft. */
  async bytesOf(image: PendingImage): Promise<Uint8Array<ArrayBuffer>> {
    const given = await this.#o.bytes(image.contentId);
    const bytes =
      given instanceof Uint8Array
        ? new Uint8Array(given)
        : new Uint8Array(await given.arrayBuffer());
    if (bytes.length !== image.size || this.#o.crypto.contentIdText(bytes) !== image.contentId) {
      this.refuse("bytes_changed", [image.contentId]);
    }
    return bytes;
  }

  /** One upload attempt under `state`, by binding sections 5.4 and 5.5. */
  async send(image: PendingImage, state: Extract<UploadState, { step: "granted" }>): Promise<void> {
    const id = image.contentId;
    if (state.sent) {
      // An earlier attempt may have completed: ask before sending again.
      const held = await this.holds(id);
      if (held === true) return this.setUpload(id, { step: "held" });
      if (held === null) this.retry("network");
    }
    const bytes = await this.bytesOf(image);
    if (!state.sent) await this.setUpload(id, { ...state, sent: true });
    this.progress("uploading");
    const response = await this.provider(`${this.pending.provider?.baseUrl ?? ""}/v1/uploads`, {
      method: "POST",
      headers: { "Whitespace-Grant": state.grant, "Content-Type": "application/octet-stream" },
      body: bytes,
    });
    if (response === null) {
      // No answer. The provider may have stored the bytes: ask it.
      const held = await this.holds(id);
      if (held === true) return this.setUpload(id, { step: "held" });
      this.retry("network");
    }
    if (response.status === 204) {
      await this.setUpload(id, { step: "held" });
      this.progress("uploading");
      return;
    }
    const code = await providerCode(response);
    switch (code) {
      case "grant_in_use": {
        const held = await this.holds(id);
        if (held === true) return this.setUpload(id, { step: "held" });
        if (held === null) this.retry("network");
        const rounds = state.rounds + 1;
        if (rounds >= MAX_ROUNDS) return this.setUpload(id, { step: "needs_grant" });
        await this.setUpload(id, { ...state, sent: true, rounds });
        this.retry("upload_running", DEFAULT_WAIT);
        break;
      }
      case "rate_limited":
      case "unavailable": {
        // Binding section 10: a wait past the grant's expiry is disregarded.
        const left = Math.max(1, state.expiresAt - this.now());
        const wait = Math.min(retryAfter(response.headers), left);
        this.retry(code === "rate_limited" ? "rate_limited" : "unavailable", wait);
        break;
      }
      case "reservation_lost":
      case "provider_failure":
      case "request_timeout":
        this.retry("unavailable", DEFAULT_WAIT);
        break;
      case "size_mismatch":
      case "hash_mismatch":
        // The bytes matched the content id here, so the transport changed them.
        this.retry("unexpected");
        break;
      case "delisted":
      case "account_not_served":
      case "too_large":
      case "unknown_media_type":
        this.refuse(code, [id]);
        break;
      default:
        // Expired, refused or unknown grants: binding section 5.5, step 4,
        // asks the hub for a new grant, which `grant` bounds.
        if (response.status >= 500) this.retry("unavailable", retryAfter(response.headers));
        await this.setUpload(id, { step: "needs_grant" });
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
          }),
        });
        continue;
      }
      this.progress("registering");
      const answer = await this.#o.client.put("/media/manifests/{manifest_id}", {
        path: { manifest_id: manifest.id },
        body: { manifest: manifest.envelope },
        ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
      });
      if (answer.ok) {
        await this.set({ manifest: Object.freeze({ ...manifest, registered: true }) });
        return;
      }
      const error = answer.error;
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
          for (const id of objects) if (id in uploads) uploads[id] = { step: "needs_grant" };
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
          post: Object.freeze({ envelope: toBase64Url(signed.envelope), id: signed.postIdText }),
        });
        // No copy of this post went out yet.
        this.#postSent = false;
        continue;
      }
      this.progress("publishing");
      const first = !this.#postSent;
      this.#postSent = true;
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
   * The hub holds no manifest of the pending post, and no post. One copy of
   * a text post sent before the abandon may still reach the hub, see
   * `abandonPost`.
   */
  | { readonly kind: "abandoned" }
  /**
   * The hub serves the post, or keeps a manifest for a post it published:
   * there is nothing to give up. `postId` is its id, if this value signed it.
   */
  | { readonly kind: "published"; readonly postId: string | null }
  /** The hub could not be reached or asked to wait: call again with `pending`. */
  | { readonly kind: "retry"; readonly pending: PendingPost; readonly error: ApiError }
  /** The store holds a newer value: read it, and abandon that one. */
  | { readonly kind: "superseded" };

export interface AbandonOptions {
  /** A client of the hub that signs with the session of the account. */
  readonly client: ApiClient;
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
 * it with the public `GET /posts/{post_id}`: a post the hub serves, or one
 * it deleted, answers `published`; only `post_not_found` lets it go on.
 * Then it deletes the manifest and every manifest the value gave up, so
 * their leases end and the provider can drop the bytes. A manifest a
 * published post names is kept by the hub (`manifest_in_use`), and this
 * answers `published`.
 *
 * After `abandoned`, one thing remains possible: a copy of the post that a
 * run sent before the abandon took the value, still in flight, reaches the
 * hub later. A post with images then names a deleted manifest and is
 * refused. A text post can be published: the hub accepts the request that
 * carries it until 300 seconds after the request's signed time by the hub
 * clock (identity protocol section 10.6), at most 600 seconds after it was
 * sent while the device clock is within the hub's window. After that,
 * `abandoned` is final.
 */
export async function abandonPost(options: AbandonOptions): Promise<Abandoned> {
  const { client, signal } = options;
  let left = options.pending;
  const set = async (next: Partial<PendingPost>): Promise<boolean> => {
    const value = Object.freeze({ ...left, ...next, revision: left.revision + 1 });
    if (!(await options.save(value))) return false;
    left = value;
    return true;
  };
  if (!(await set({ abandoned: true }))) return { kind: "superseded" };
  const post = left.post;
  if (post !== null) {
    const answer = await client.get("/posts/{post_id}", {
      path: { post_id: post.id },
      ...(signal !== undefined && { signal }),
    });
    if (answer.ok) return { kind: "published", postId: post.id };
    // A deleted post is not served either: its manifest is no longer in use.
    const error = answer.error;
    if (!(error instanceof ApiProblem && error.status === 404 && error.is("post_not_found"))) {
      return { kind: "retry", pending: left, error };
    }
  }
  const ids = [...left.retired, ...(left.manifest === null ? [] : [left.manifest.id])];
  for (const id of ids) {
    const answer = await client.delete("/media/manifests/{manifest_id}", {
      path: { manifest_id: id },
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok) {
      const error = answer.error;
      if (error instanceof ApiProblem && error.is("manifest_in_use")) {
        return { kind: "published", postId: post?.id ?? null };
      }
      if (!(error instanceof ApiProblem && error.is("manifest_not_found"))) {
        return { kind: "retry", pending: left, error };
      }
    }
    const next = {
      retired: Object.freeze(left.retired.filter((other) => other !== id)),
      ...(left.manifest?.id === id && { manifest: null }),
    };
    if (!(await set(next))) return { kind: "superseded" };
  }
  return { kind: "abandoned" };
}
