// What the composer asks of a platform to publish a video or a file of
// sound, and what it says of a file it does not take.

import type { CopyFacts, CopyRefusal } from "@whitespace/crypto/clean-copy";
import type { Camera } from "../photos/camera";
import { matches } from "../photos/plan";
import type { EncodedPhoto, FileBytes } from "../photos/prepare";

/** What a recording is published as. A story is one video that fills its frame. */
export type RecordingUse = "post" | "story";

/** The longest video of each, in seconds: the hub's limits (`POST_MAX_DURATION_SECS` and `STORY_MAX_DURATION_SECS` of `ws-video`). A sound has none. */
export const MAX_SECONDS: Readonly<Record<RecordingUse, number>> = { post: 600, story: 60 };

/** The most grapheme clusters the title of a sound may hold (posts protocol section 9.5). */
export const TITLE_MAX = 200;

/** The largest file a post takes, in bytes (`crates/ws-video`). */
export const MAX_BYTES = 1024 ** 3;

/** The free space that a phone needs for the copy of a file of `size` bytes, with a reserve for the system. */
export const roomFor = (size: number): number => size + 200_000_000;

/** A picked file on a phone, whose `Blob` does not read from the disk. */
export type PhoneFile = {
  /** How the native client core finds it, or `null` if it is not on the phone. */
  readonly source: string | null;
  /** Its address, by which the system opens it. */
  readonly uri: string;
  readonly size: number;
  /** Closes it, and deletes the copy that a picker made of it. */
  readonly release: () => Promise<void>;
};

/** A file the person picked, which stays on the disk. */
export type PickedRecording = {
  readonly name: string;
  readonly blob: (Blob & { readonly release?: undefined }) | PhoneFile;
};

/** The clean copy of a picked file, on the disk until `release`. */
export type RecordingCopy = CopyFacts & {
  /** The size a video shows at, or `null` for sound. */
  readonly picture: { readonly width: number; readonly height: number } | null;
  /** Whether it holds pictures from before the start a trim gave the video, which a download shows. */
  readonly hiddenStart: boolean;
  readonly blob: FileBytes;
  /** An address in this app that plays the copy. */
  readonly uri: string;
  readonly release: () => void;
};

/** The picture a video shows before it plays: a JPEG of exactly the video's size. */
export type Poster = EncodedPhoto & { readonly contentId: string };

/** Why a video or a sound is not published, one for each thing a person can do about it. */
export type RecordingRefusal =
  | "format"
  | "codec"
  | "hdr"
  | "sound"
  | "too_long"
  | "too_large"
  | "quality"
  | "shape"
  | "layout"
  | "damaged"
  | "no_room"
  /** Another app holds the file, such as one of a cloud, and cannot give all of it. */
  | "not_on_phone"
  /** The browser makes no picture of the video. */
  | "no_picture"
  /** The time of an upload passed before the file was there. */
  | "too_slow"
  /** The provider takes no file part by part, and a phone sends it no other way. */
  | "no_parts"
  /** The provider lost it, and this device has none: it came with the last draft of a part. */
  | "gone";

/**
 * What a browser can cure by converting the video. It passes the sound on as it
 * is. So one of these on the web says that this browser could not convert it.
 */
export const CURED_BY_BROWSER: ReadonlySet<RecordingRefusal> = new Set<RecordingRefusal>([
  ...(["codec", "hdr", "quality", "too_large"] as const),
]);

/** `no_room` for work that writes as many bytes, which are not those of the picked file. */
export type NoRoom = { readonly noRoomFor: number };

export type RecordingKit = {
  /** Whether it converts a video that the hub does not take as it is. */
  readonly converts?: boolean;
  /** Whether the build offers a video as a story too. */
  readonly stories: boolean;
  /** Lets the person pick one file, or `null`. */
  readonly pick: (use: RecordingUse) => Promise<PickedRecording | null>;
  /** Lets the person pick a stored file, where `pick` shows videos alone. */
  readonly pickFile?: (use: RecordingUse) => Promise<PickedRecording | null>;
  /** The camera of the phone, for a video with sound, where the browser can open it. */
  readonly film?: Camera<PickedRecording>;
  /** Keeps the screen on until the answer is called: a phone that locks itself stops the work. */
  readonly stayAwake?: () => () => void;
  /** Writes the clean copy, refuses a file that `use` cannot have, and tells the share of the work that is done, and whether it converts the video. `null` once `signal` aborted. */
  readonly copy: (
    source: PickedRecording["blob"],
    use: RecordingUse,
    signal: AbortSignal,
    onShare: (share: number, converted?: boolean) => void,
  ) => Promise<RecordingCopy | RecordingRefusal | NoRoom | null>;
  /** The picture of the video at `seconds`, or `null` if the platform makes none. */
  readonly poster: (copy: RecordingCopy, seconds: number) => Promise<Poster | null>;
};

const COPY_REFUSALS: Readonly<Record<CopyRefusal, RecordingRefusal>> = {
  unreadable: "damaged",
  not_written: "no_room",
  changed: "damaged",
  truncated: "damaged",
  // The file is an MP4, whose boxes do not fit what the copy can carry over.
  malformed: "layout",
  over_file_size: "too_large",
  over_duration: "too_long",
  over_bitrate: "quality",
  over_sync_gap: "layout",
  over_dimensions: "quality",
  over_moov_size: "layout",
  over_unit_size: "quality",
  over_segments: "layout",
  fragmented: "layout",
  no_video_track: "format",
  no_audio_track: "format",
  multiple_video_tracks: "layout",
  multiple_audio_tracks: "layout",
  unsupported_codec: "codec",
  unsupported_profile: "hdr",
  unsupported_rotation: "layout",
  unsupported_edit_list: "layout",
  unsupported_audio: "sound",
  unexpected: "damaged",
};

export function refusalOfCopy(code: CopyRefusal): RecordingRefusal {
  return COPY_REFUSALS[code];
}

/**
 * Whether the hub publishes a video of this size: from 9:16 to 16:9 in a
 * post (posts protocol section 12.1), 9:16 alone as a story (stories
 * protocol section 7.4).
 */
export function shapeFits(width: number, height: number, use: RecordingUse): boolean {
  if (use === "story") return matches(width, height, 4);
  const between = width * 16 >= height * 9 && width * 9 <= height * 16;
  return between || matches(width, height, 4) || matches(width, height, 6);
}
