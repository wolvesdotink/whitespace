// A video or a recording of a verified post, as the app shows and plays it.

import type { RecordingRead } from "@whitespace/crypto/feed";
import type { PostImage } from "../images/read";
import type { RecordingWay } from "../state/images";

export type PostRecording = {
  readonly medium: "video" | "sound";
  /** The content id of its original, or `null` for a file of this device. */
  readonly original: string | null;
  /** The title of a recording, empty for a video. */
  readonly title: string;
  /** What the creator says the video shows, or the recording's cover; empty when they said nothing. */
  readonly altText: string;
  /** The poster or the cover, framed as `ratio` says, or `null` without one. A draft gives the address of its file. */
  readonly picture: PostImage | string | null;
  /** Width over height of the box it stands in (posts protocol sections 8.6 and 8.7). */
  readonly ratio: number;
  /** How long it plays, as its creator signed it. */
  readonly seconds: number;
  /** Whether the hub took it down before the page was read. */
  readonly removed: boolean;
  /**
   * Asks for what to play. Nothing calls it before a person presses play or
   * a story shows. A post's asks the hub for the post again first, so that a
   * video taken down since does not start; a story's was read with its list.
   * Each download, now and later, goes the way that `way` says. A draft gives the address of its file instead, and a kept story
   * the bytes of its file, which are read once it is to play, or `null` if they are gone.
   */
  readonly open:
    | {
        /** The account that signed it, 32 lowercase hex digits. */
        readonly account: string;
        readonly read: (signal: AbortSignal, way: RecordingWay) => Promise<RecordingRead>;
      }
    | { readonly file: () => Promise<Uint8Array | null> }
    | string;
};

/** The box of a video of this size: its own shape, up to 16 to 9 either way (posts protocol section 8.6). */
export const videoRatio = (width: number, height: number): number =>
  Math.min(16 / 9, Math.max(9 / 16, width / height));
