// What shows and plays a recording on a phone: the system's own player,
// which reads from the server of `@whitespace/crypto/phone-feed`.

import type { OpenRecording, RecordingFailure } from "@whitespace/crypto/feed";
import { feedPhone, mostLines } from "@whitespace/crypto/phone-feed";
import { Dimensions } from "react-native";
import { RECORDINGS_OFFERED } from "../recordings/offered";
import type { Seat } from "./PhonePlayer";

export { PhonePlayer as Player } from "./PhonePlayer";

/** Whether this build plays the videos and sounds of posts, and those of stories. */
export const PLAYS = RECORDINGS_OFFERED;
export const PLAYS_STORIES = false;

/** `attach` of `@whitespace/crypto/feed` for a phone: plays `open` in `seat` until the answer is called. */
export function attach(
  seat: Seat,
  open: OpenRecording,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure) => void,
): () => void {
  if (typeof open === "string") {
    begins(0);
    seat.start({ uri: open }, () => failed("platform"));
    return () => undefined;
  }
  const feed = feedPhone(
    open,
    { box: seat.box, lines: mostLines(Dimensions.get("screen"), true), from },
    (uri, begin) => {
      begins(begin);
      seat.start({ uri, contentType: "hls" }, feed.gaveUp);
    },
    failed,
  );
  return feed.detach;
}

/** A kept story has its video as a file of the browser, and no phone plays one yet. */
export function attachKept(_: unknown, __: unknown, failed: () => void): () => void {
  failed();
  return () => undefined;
}
