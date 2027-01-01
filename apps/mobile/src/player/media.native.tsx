// What shows and plays a recording on a phone: the system's own player,
// which reads from the server of `@whitespace/crypto/phone-feed`.

import type { Feed, OpenRecording, Quality, RecordingFailure } from "@whitespace/crypto/feed";
import { feedPhone, mostLines } from "@whitespace/crypto/phone-feed";
import { Dimensions } from "react-native";
import { RECORDINGS_OFFERED } from "../recordings/offered";
import type { Seat } from "./PhonePlayer";

export { placed } from "../recordings/nativeRecordings";
export { PhonePlayer as Player } from "./PhonePlayer";

/** Whether this build plays videos and sounds. */
export const PLAYS = RECORDINGS_OFFERED;

/** `attach` of `@whitespace/crypto/feed` for a phone: plays `open` in `seat` until `detach`. */
export function attach(
  seat: Seat,
  open: OpenRecording,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure) => void,
  quality: Quality = "automatic",
): Feed {
  let chosen = quality;
  if (typeof open === "string") {
    begins(0);
    seat.start({ uri: open }, () => failed("platform"), false);
    return { detach: () => undefined, choose: () => undefined };
  }
  const feed = feedPhone(
    open,
    { box: seat.box, lines: mostLines(Dimensions.get("screen"), true), from, quality },
    (uri, begin) => {
      begins(begin);
      seat.start({ uri, contentType: "hls" }, feed.gaveUp, chosen === "sparing");
    },
    failed,
  );
  return {
    detach: feed.detach,
    choose(next) {
      chosen = next;
      feed.choose(next);
    },
  };
}
