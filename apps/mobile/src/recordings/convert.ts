// Turns a video that the hub does not take into one that it does, with the
// decoders and encoders of an Android phone (`ConvertVideoModule`).

import { requireNativeModule } from "expo";
import {
  MAX_SECONDS,
  type NoRoom,
  type PhoneFile,
  type RecordingRefusal,
  type RecordingUse,
  roomFor,
  shapeFits,
} from "./prepare";

type Converter = {
  look(video: string): Promise<{
    readonly width: number;
    readonly height: number;
    readonly durationMillis: number;
    readonly frames: number | null;
  }>;
  convert(
    video: string,
    target: string,
    width: number,
    height: number,
    bitrate: number,
    rate: number | null,
  ): Promise<boolean>;
  share(target: string): Promise<number | null>;
  stop(target: string): Promise<void>;
};

const CURED: ReadonlySet<unknown> = new Set<RecordingRefusal>(["codec", "hdr", "quality", "sound"]);

/** Whether a conversion can cure why a file was refused. */
export const isCured = (made: unknown): made is RecordingRefusal => CURED.has(made);

const VIDEO_BITRATE = 8_000_000;
/** More than an encoder of sound writes per second. */
const SOUND_BITRATE = 256_000;
const PICTURES_PER_SECOND = 60;

/** At most 1920 by 1080 either way round, in the even sides that encoders take. */
function fitted(width: number, height: number) {
  const scale = Math.min(1, 1920 / Math.max(width, height), 1080 / Math.min(width, height));
  const even = (side: number) => 2 * Math.round((side * scale) / 2);
  return { width: even(width), height: even(height) };
}

/**
 * Writes the video of `picked`, which was refused for `why`, to the path
 * `target`, in H.264 with 8 bits and AAC. A file that `use` cannot have, or
 * that finds no room, is refused before the work begins. `why` comes back if
 * the phone cannot do it, and `null` once `signal` aborted.
 */
export async function convertVideo(
  { uri, size }: PhoneFile,
  why: RecordingRefusal,
  use: RecordingUse,
  target: string,
  free: number,
  signal: AbortSignal,
  onShare: (share: number) => void,
): Promise<"converted" | RecordingRefusal | NoRoom | null> {
  const converter = requireNativeModule<Converter>("WhitespaceConvertVideo");
  const facts = await converter.look(uri).catch(() => null);
  if (signal.aborted) return null;
  if (facts === null || Math.min(facts.width, facts.height, facts.durationMillis) <= 0) return why;
  const seconds = facts.durationMillis / 1000;
  if (seconds > MAX_SECONDS[use]) return "too_long";
  if (!shapeFits(facts.width, facts.height, use)) return "shape";
  const bitrate = Math.floor(Math.min(VIDEO_BITRATE, (2 * size * 8) / seconds));
  // The result and its clean copy lie on the disk at the same time.
  const written = 2 * Math.ceil(((bitrate + SOUND_BITRATE) * seconds) / 8);
  if (free < roomFor(written)) return { noRoomFor: written };

  const { width, height } = fitted(facts.width, facts.height);
  // Phones record a little above the round number. Before Android 9 nobody counts the pictures.
  const thins = facts.frames === null || facts.frames / seconds > PICTURES_PER_SECOND + 1;
  const rate = thins ? PICTURES_PER_SECOND : null;
  const stop = () => void converter.stop(target);
  signal.addEventListener("abort", stop);
  let runs = true;
  const watch = setInterval(async () => {
    const share = await converter.share(target).catch(() => null);
    if (runs && share !== null) onShare(share);
  }, 500);
  onShare(0);
  try {
    const isThere = await converter.convert(uri, target, width, height, bitrate, rate);
    if (signal.aborted) return null;
    return isThere ? "converted" : why;
  } finally {
    runs = false;
    clearInterval(watch);
    signal.removeEventListener("abort", stop);
  }
}
