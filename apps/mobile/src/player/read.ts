// A video or a recording of a verified post, as the app shows and plays it.

import type { DerivedObject, DownloadResult, Playback } from "@whitespace/crypto";
import { failureOf, type PostImage } from "../images/read";

/** Why nothing plays. Only `unreachable` can change on another try. */
export type RecordingFailure =
  /** The hub or every provider did not answer with it. */
  | "unreachable"
  /** What arrived is not what the hub signed for this post, or breaks its rules for playlists. */
  | "altered"
  /** The post, or its video or recording, was taken down. */
  | "removed"
  /** Its account shows it only to people who are signed in. */
  | "signed_in_only"
  /** This browser cannot play it. */
  | "platform";

/** Fetches one object of a recording. Its bytes come out only once they match what the hub signed. */
export type LoadObject = (object: DerivedObject, signal: AbortSignal) => Promise<DownloadResult>;

export type RecordingRead =
  | { readonly kind: "ready"; readonly playback: Playback; readonly load: LoadObject }
  | { readonly kind: "failed"; readonly failure: RecordingFailure };

export type PostRecording = {
  readonly medium: "video" | "sound";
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
   * Asks the hub for the post again and for what to play, so that a video
   * taken down since does not start. Nothing calls it before a person
   * presses play. A draft gives the address of its file instead.
   */
  readonly open: ((signal: AbortSignal) => Promise<RecordingRead>) | string;
};

/** What a failed download of a playlist or a segment says to a person. */
export function downloadFailure(result: Extract<DownloadResult, { ok: false }>): RecordingFailure {
  if (result.reason === "unsupported_platform") return "platform";
  return failureOf(result.attempts) === "altered" ? "altered" : "unreachable";
}
