// Publishing a post with images: upload each original to the hub's hosted
// provider over the storage HTTP binding, register the media manifest,
// publish the post. One value, `PendingPost`, holds everything a retry
// needs, and `publishPost` advances it from wherever it stopped, so running
// it again, or after any lost answer, ends with one manifest, one post and
// no upload of an object the provider holds.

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
  /** The signed post, once signed. The hub may have published it. */
  readonly post: { readonly envelope: string; readonly id: string } | null;
  /** Manifests this value signed and gave up, for `abandonPost` to delete. */
  readonly retired: readonly string[];
}

/** What `preparePost` and `revisePost` return. */
export type Prepared =
  | { readonly ok: true; readonly pending: PendingPost }
  | { readonly ok: false; readonly fault: DraftFault | { readonly code: "post_signed" } };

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
 * may be published, so a revision fails with `post_signed` until
 * `publishPost` has settled it.
 */
export function revisePost(
  crypto: WhitespaceCrypto,
  pending: PendingPost,
  draft: PostDraft,
): Prepared {
  if (pending.post !== null) return { ok: false, fault: { code: "post_signed" } };
  const prepared = preparePost(crypto, draft);
  if (!prepared.ok) return prepared;
  const next = prepared.pending;
  if (sameOriginals(images(pending.blocks), images(next.blocks))) {
    return {
      ok: true,
      pending: Object.freeze({
        ...pending,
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
   * The hub's or the provider's code. The media and posts codes of
   * `@whitespace/api-client`, the provider codes of storage HTTP binding
   * section 9, `bytes_changed` if the bytes given for an original are not
   * the ones the draft names, `unsafe_address` for a provider address this
   * module does not send to, or `unexpected`.
   */
  readonly code: MediaProblemCode | PostProblemCode | ProviderCode | LocalCode;
  /** The content ids at fault, from the problem's `objects` or the upload. */
  readonly objects: readonly string[];
  /** The block at fault, counted from 0, for a post refusal. */
  readonly block: number | null;
}

/** The codes of storage HTTP binding section 9 an upload can end with. */
export type ProviderCode =
  | "delisted"
  | "account_not_served"
  | "too_large"
  | "unknown_media_type"
  | "wrong_provider";

/** Codes of this module. */
export type LocalCode = "bytes_changed" | "unsafe_address" | "unexpected";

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
  /** The person or the app must change something, see `Refusal`. */
  | { readonly kind: "refused"; readonly pending: PendingPost; readonly refusal: Refusal }
  /** The signal aborted the run. `pending` is where it stopped. */
  | { readonly kind: "aborted"; readonly pending: PendingPost };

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
  readonly pending: PendingPost;
  /** The bytes of the original with this content id, as the person picked them. */
  readonly bytes: (contentId: string) => Promise<Uint8Array | Blob>;
  /**
   * Keeps `pending`. Awaited before every request that the new value
   * describes, so a run that stops anywhere, also by a crash, finds the
   * signed manifest and post it may have sent. If it throws, the run stops
   * and the error propagates.
   */
  readonly save: (pending: PendingPost) => Promise<void>;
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

/** A result without its value, which `Run.stop` adds. */
type Outcome = PublishResult extends infer R
  ? R extends PublishResult
    ? Omit<R, "pending">
    : never
  : never;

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
  /** Content ids for which this run fetched a new grant after a refusal. */
  readonly #regranted = new Set<string>();

  constructor(options: PublishOptions) {
    this.#o = options;
    this.pending = options.pending;
    this.#fetch = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
  }

  async set(next: Partial<PendingPost>): Promise<void> {
    this.pending = Object.freeze({ ...this.pending, ...next });
    await this.#o.save(this.pending);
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
        const headers = error.read().headers;
        if (error.is("rate_limited")) this.retry("rate_limited", retryAfter(headers));
        if (
          error.status >= 500 ||
          error.is("unavailable") ||
          error.is("busy") ||
          error.is("hub_key_unusable")
        ) {
          this.retry("unavailable", retryAfter(headers));
        }
        const data = error.read();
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
    for (;;) {
      this.checkAbort();
      const state = this.pending.uploads[image.contentId] ?? { step: "needs_grant" };
      if (state.step === "held") return;
      if (state.step === "needs_grant") {
        await this.grant(image);
        continue;
      }
      if (state.expiresAt <= this.now()) {
        // The provider refuses an upload under an expired grant; a new one
        // costs one round trip to the hub (binding section 5.5).
        await this.setUpload(image.contentId, { step: "needs_grant" });
        continue;
      }
      await this.send(image, state);
    }
  }

  async grant(image: PendingImage): Promise<void> {
    const code = this.#o.crypto.mediaTypeCode(image.mediaType);
    if (code === null) this.refuse("unknown_media_type", [image.contentId]);
    const answer = await this.#o.client.post("/media/grants", {
      body: { content_id: image.contentId, size: image.size, media_type: code, role: ORIGINAL },
      ...(this.#o.signal !== undefined && { signal: this.#o.signal }),
    });
    if (!answer.ok) this.failed(answer.error);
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
    await this.setUpload(image.contentId, {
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
        // asks the hub for a new grant. Once per original and run.
        if (response.status >= 500) this.retry("unavailable", retryAfter(response.headers));
        if (this.#regranted.has(id)) this.refuse("unexpected", [id]);
        this.#regranted.add(id);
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
          // Deleted elsewhere, and never accepted again: sign a new one.
          await this.set({ manifest: null });
          continue;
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
        continue;
      }
      this.progress("publishing");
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
      if (error instanceof ApiProblem && error.status < 500 && !error.is("rate_limited")) {
        // A refusal: the hub did not publish this post, so the person may
        // change the draft and sign again.
        await this.set({ post: null });
      }
      this.failed(error);
    }
  }
}

/**
 * Publishes `options.pending`, from wherever it stopped: uploads the
 * originals the provider does not hold, registers the manifest, publishes
 * the post. It never waits: a step that must wait ends the run with
 * `retry` and the seconds to wait. Each value `save` receives replaces the
 * one before.
 */
export async function publishPost(options: PublishOptions): Promise<PublishResult> {
  const run = new Run(options);
  try {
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
  /** Nothing of the pending post stays at the hub. */
  | { readonly kind: "abandoned" }
  /**
   * The hub keeps the manifest for a published post: the pending post was
   * published. `postId` is its id, if this value signed it.
   */
  | { readonly kind: "published"; readonly postId: string | null }
  /** The hub could not be reached or asked to wait: try again. */
  | { readonly kind: "retry"; readonly pending: PendingPost; readonly error: ApiError };

/**
 * Gives up a pending post: deletes its manifest and every manifest it gave
 * up at the hub, so their leases end and the provider can drop the bytes.
 * Uploads without a manifest need nothing: the provider drops them when
 * their upload hold of six hours ends (storage protocol section 10.3).
 * A manifest a published post names is kept by the hub; then the post is
 * published and this says so.
 */
export async function abandonPost(
  client: ApiClient,
  pending: PendingPost,
  signal?: AbortSignal,
): Promise<Abandoned> {
  const ids = [...pending.retired, ...(pending.manifest === null ? [] : [pending.manifest.id])];
  let left = pending;
  for (const id of ids) {
    const answer = await client.delete("/media/manifests/{manifest_id}", {
      path: { manifest_id: id },
      ...(signal !== undefined && { signal }),
    });
    if (!answer.ok) {
      const error = answer.error;
      if (error instanceof ApiProblem && error.is("manifest_in_use")) {
        return { kind: "published", postId: pending.post?.id ?? null };
      }
      if (!(error instanceof ApiProblem && error.is("manifest_not_found"))) {
        return { kind: "retry", pending: left, error };
      }
    }
    left = Object.freeze({
      ...left,
      retired: Object.freeze(left.retired.filter((other) => other !== id)),
      ...(left.manifest?.id === id && { manifest: null }),
    });
  }
  return { kind: "abandoned" };
}
