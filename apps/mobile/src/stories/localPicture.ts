import type { AspectRatioCode } from "@whitespace/crypto";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { PostImage } from "../images/read";
import type { AccountApi } from "../session/controller";
import { ImageStore } from "../state/images";
import type { StoryArchive } from "../state/storyArchive";

/** The aspect ratio code of 9:16, the one a story takes (stories protocol section 7.2). */
export const STORY_ASPECT = 4;

/** A photo on this device as `StoryFrame` takes it, under `id` in its image store. No provider has it. */
export function localPicture(
  id: string,
  { size, mediaType, altText }: Pick<PostImage, "size" | "mediaType" | "altText">,
  aspect: AspectRatioCode = STORY_ASPECT,
): PostImage {
  return {
    account: "",
    original: id,
    size,
    mediaType,
    altText,
    locations: [],
    ratio: ratioOf(aspect),
    hints: null,
    addresses: async () => [],
    shownBy: { id: "", inProject: false },
  };
}

/** The photos of the kept stories, read from `archive`. */
export function keptImages(
  archive: Pick<StoryArchive, "photo">,
  decode: AccountApi["decodeImage"],
): ImageStore {
  return new ImageStore(async ({ original, mediaType }) => {
    const bytes = await archive.photo(original);
    if (decode === undefined) return { kind: "failed", failure: "platform" };
    if (bytes === null) return { kind: "failed", failure: "unreachable" };
    if ((await decode.draws?.(mediaType ?? "")) === false) {
      return { kind: "failed", failure: "old_browser" };
    }
    const image = await decode(bytes, mediaType ?? "");
    return image === null
      ? { kind: "failed", failure: "undecodable" }
      : { kind: "shown", image, hintsFit: false };
  });
}
