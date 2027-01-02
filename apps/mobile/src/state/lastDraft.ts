// What the last draft of a part gives the form for the next one: its words,
// its pictures, loaded back, and its video or sound, which stays where it is.

import type { AspectRatioCode, PendingPost } from "@whitespace/crypto";
import type { DraftRead, HeldFiles } from "../collaborations/api";
import type { ImageDecoder, PostImage } from "../images/read";
import { ASPECT_CODES, PUBLISH_TYPE } from "../photos/plan";
import { inMemory, type PreparedPhoto } from "../photos/prepare";
import type { PostRecording } from "../player/read";
import type { RecordingCopy } from "../recordings/prepare";
import type { ImageStore } from "./images";

/** Loads a picture of the draft as the copy it was published from, byte for byte, or `null` if it does not come. */
export type LoadPicture = (
  image: PostImage,
  aspect: AspectRatioCode,
) => Promise<PreparedPhoto | null>;

/** `LoadPicture` by the way that `images` has for each provider. */
export const pictureLoader =
  (images: Pick<ImageStore, "load">, decode: ImageDecoder | undefined): LoadPicture =>
  async (image, aspect) => {
    const { mediaType } = image;
    if (mediaType !== PUBLISH_TYPE && mediaType !== "image/avif") return null;
    // Where the browser cannot draw it, a smaller version would come in its place.
    if ((await decode?.draws?.(mediaType)) === false) return null;
    const loaded = await images.load(image);
    // The form keeps it for longer than the store does.
    const drawn = loaded && (await decode?.(loaded.bytes, mediaType));
    if (!loaded || !drawn) return null;
    const { width, height, uri, release } = drawn;
    const file = { contentId: image.original, size: loaded.bytes.length, width, height, aspect };
    return { ...file, mediaType, blob: inMemory(loaded.bytes), uri, release };
  };

/** A last draft of a post, or of a story. */
export type LastDraft<K extends "text" | "story"> = Extract<DraftRead, { kind: K }>;

/** The video or the sound of a last draft, whose file only the provider has. */
export type LastRecording = {
  readonly shown: PostRecording;
  readonly file: Pick<RecordingCopy, "contentId" | "size" | "durationMillis">;
};

/** `shown` with what `held` says of its file, or `null` if the hub withholds it. */
export function lastRecording(shown: PostRecording, held: HeldFiles): LastRecording | null {
  const block = held.blocks.find((one) => one.recordingOriginal === shown.original);
  const { recordingOriginal: contentId, recordingSize: size, durationMs } = block ?? {};
  if (shown.removed || !contentId || !size || !durationMs) return null;
  return { shown, file: { contentId, size, durationMillis: durationMs } };
}

/** The frame in which `held` shows `image`. */
export function aspectOf({ original }: PostImage, held: HeldFiles): AspectRatioCode | null {
  const code = held.blocks.find(({ imageOriginal }) => imageOriginal === original)?.aspectRatio;
  return ASPECT_CODES.find((known) => known === code) ?? null;
}

/** That `held` needs no upload of any of its files. */
export function heldUploads({ blocks }: HeldFiles): PendingPost["uploads"] {
  const ids = blocks.flatMap((block) => [block.recordingOriginal, block.imageOriginal]);
  return Object.fromEntries(ids.flatMap((id) => (id == null ? [] : [[id, { step: "held" }]])));
}
