// The photos of private messages on their way to the hub's storage and back
// (docs/protocol/messaging.md, section 10). Only sealed bytes pass through
// here: `Messages` holds the messenger that seals and opens them.

import type { ApiClient } from "@whitespace/api-client";
import type { Clock, WhitespaceCrypto } from "./core.ts";
import { type DownloadOptions, type DownloadResult, downloadImage } from "./download.ts";
import {
  type GrantProvider,
  type Halt,
  OriginalUpload,
  type RetryReason,
  refused,
  type UploadRefusalCode,
  type UploadState,
} from "./publish.ts";

/** Where a photo lies sealed, and the key that opens it. */
export interface MessagePhoto {
  /** Of the sealed bytes, 66 hex digits. */
  readonly content_id: string;
  /** 64 hex digits. Whoever has it can see the photo. */
  readonly key: string;
  /** Of the photo itself. */
  readonly size: number;
  /** What its sender says it is: `image/jpeg`, `image/png` or `image/webp`. */
  readonly media_type: string;
  /** The providers that hold it. Empty while it waits for its upload. */
  readonly locations: readonly string[];
}

/** A photo that `uploadPhotos` could not bring to the hub's storage. */
export interface PhotoHalt {
  /** The conversation and the number of the line. */
  readonly id: string;
  readonly line: number;
  /** Why it waits, or the code that refused it. */
  readonly reason: RetryReason | UploadRefusalCode;
}

/** `damaged`: its sender named a key or a size that do not fit the bytes. */
export type PhotoResult = DownloadResult | { readonly ok: false; readonly reason: "damaged" };

/** What a seal adds to a photo. */
const SEAL_BYTES = 40;

/** Refusals of this device or its account, which say nothing about the photo. */
const NOT_THE_PHOTO: readonly UploadRefusalCode[] = [
  "account_closed",
  "account_suspended",
  "device_clock",
  "device_not_accepted",
  "device_paused",
];

/** Whether no later try can bring the photo there. */
export function isFinal(halt: Halt<UploadRefusalCode>): boolean {
  return halt.kind === "refused" && !NOT_THE_PHOTO.includes(halt.refusal.code);
}

/** Uploads `sealed` for a conversation, or with `null` as a part of a backup. Gives the provider that holds it, or why none does. */
export async function uploadSealed(
  options: {
    readonly crypto: WhitespaceCrypto;
    readonly client: ApiClient;
    readonly clock: Clock;
    readonly fetch?: (input: string, init: RequestInit) => Promise<Response>;
    readonly signal?: AbortSignal;
  },
  conversation: string | null,
  contentId: string,
  sealed: Uint8Array,
): Promise<string | Halt<UploadRefusalCode>> {
  const held: { state: UploadState; provider: GrantProvider | null } = {
    state: { step: "needs_grant", altered: 0 },
    provider: null,
  };
  const upload = new OriginalUpload({
    ...options,
    conversation,
    contentId,
    size: sealed.length,
    mediaType: "application/octet-stream",
    bytes: async () => sealed,
    state: () => held.state,
    setState: async (state) => {
      held.state = state;
    },
    provider: () => held.provider,
    setProvider: async (provider) => {
      held.provider = provider;
    },
  });
  // No upload ends well without the grant that names the provider.
  return (await upload.run()) ?? held.provider?.id ?? refused("unexpected");
}

/** Downloads the sealed bytes that `photo` names, checked by size and content id. The sender does not learn of it. */
export function downloadSealed(
  photo: MessagePhoto,
  options: Omit<DownloadOptions, "image">,
): Promise<DownloadResult> {
  const { content_id: original, locations } = photo;
  const image = { original, size: photo.size + SEAL_BYTES, mediaType: photo.media_type, locations };
  return downloadImage({ ...options, image, unattributed: true });
}
