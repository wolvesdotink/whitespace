// The web build's videos and sound: the browser's file input, the clean copy
// of the client core's worker, and a picture drawn from the video.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import type * as CleanCopies from "@whitespace/crypto/clean-copy";
import { pickFiles, takesFromCamera, writeJpeg } from "../photos/webPhotos";
import { MAX_SECONDS, type RecordingKit, refusalOfCopy, shapeFits } from "./prepare";

const VIDEO = "video/mp4,video/quicktime,.mp4,.m4v,.mov";
const ACCEPT = { post: `${VIDEO},audio/mp4,.m4a`, story: VIDEO };

/** How long the browser may take for a picture. It draws one in far less than a second, if it can. */
const POSTER_MS = 20_000;

/** Loads the part of the client core that writes copies, a chunk of its own: few posts need it. */
type Load = () => Promise<typeof CleanCopies>;

export const webRecordings = (
  load: Load,
  crypto: WhitespaceCrypto,
  stories: boolean,
): RecordingKit => ({
  stories,
  pick: async (use) => (await pickFiles(ACCEPT[use], false))[0] ?? null,
  ...(takesFromCamera() && {
    film: {
      isSystem: true,
      asks: async () => false,
      open: async () => {
        const [taken] = await pickFiles("video/*", false, true);
        return taken === undefined ? { kind: "closed" } : { kind: "taken", taken };
      },
      left: async () => null,
    },
  }),
  copy: async (source, use, signal, onProgress) => {
    // How every MP4, MOV and M4A file starts.
    if (!(source instanceof Blob) || (await source.slice(4, 8).text()) !== "ftyp") return "format";
    const { copySound, copyVideo } = await load();
    const video = await copyVideo(crypto, source, MAX_SECONDS[use], { signal, onProgress });
    const made =
      use === "post" && video.kind === "refused" && video.code === "no_video_track"
        ? await copySound(crypto, source, { signal, onProgress })
        : video;
    if (made.kind === "aborted") return null;
    if (made.kind === "refused") return refusalOfCopy(made.code);
    const { file, release, contentId, size, durationMillis } = made.copy;
    const picture = video.kind === "copied" ? video.copy : null;
    if (picture !== null && !shapeFits(picture.width, picture.height, use)) {
      await release();
      return "shape";
    }
    const uri = URL.createObjectURL(file);
    return {
      contentId,
      size,
      durationMillis,
      picture,
      hiddenStart: picture?.hiddenStart ?? false,
      blob: file,
      uri,
      release: () => {
        URL.revokeObjectURL(uri);
        void release();
      },
    };
  },
  poster: async ({ uri, picture }, seconds) => {
    if (picture === null) return null;
    const video = document.createElement("video");
    const late = AbortSignal.timeout(POSTER_MS);
    const reached = (event: string) =>
      new Promise<void>((resolve, reject) => {
        video.addEventListener(event, () => resolve(), { once: true });
        video.addEventListener("error", reject, { once: true });
        late.addEventListener("abort", reject, { once: true });
      });
    try {
      const loaded = reached("loadeddata");
      video.muted = true;
      video.playsInline = true;
      video.preload = "auto";
      video.src = uri;
      await loaded;
      const there = reached("seeked");
      video.currentTime = seconds;
      await there;
      const photo = await writeJpeg(video, {
        x: 0,
        y: 0,
        width: video.videoWidth,
        height: video.videoHeight,
        outWidth: picture.width,
        outHeight: picture.height,
      });
      if (photo === null) return null;
      const bytes = new Uint8Array(await photo.blob.arrayBuffer());
      return { ...photo, contentId: crypto.contentIdText(bytes) };
    } catch {
      return null;
    } finally {
      video.removeAttribute("src");
      video.load();
    }
  },
});

/** Deletes the copies that closed tabs left on the disk, as the session on this device ends. */
export async function removeCopies(load: Load): Promise<void> {
  const { removeLeftovers } = await load();
  await removeLeftovers();
}
