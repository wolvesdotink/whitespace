// Turns a video that the hub does not take into one that it does, with the
// decoders and encoders of the phone (`ConvertVideoModule`).

import { requireNativeModule } from "expo";
import { File } from "expo-file-system";
import { readPart } from "../photos/nativePhotos";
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

const [MOOV, HDLR, SOUN] = [0x6d6f6f76, 0x68646c72, 0x736f756e];
/** As `MAX_MOOV_BYTES` of `ws-video`, which has the last word on the result. */
const MOST_MOOV = 4 * 1024 * 1024;
const MOST_BOXES = 1000;

/**
 * Whether the MP4 or MOV file at `uri`, of `length` bytes, has a track of sound, in whatever
 * format. The phones leave out sound that they do not know, without a word,
 * and an iPhone does not even list it. Throws for a file it cannot follow.
 */
async function hasSound(uri: string, length: number): Promise<boolean> {
  const file = new File(uri);
  let at = 0;
  for (let boxes = 0; boxes < MOST_BOXES; boxes++) {
    const head = new DataView((await readPart(file, at, at + 16)).buffer);
    const short = head.getUint32(0);
    // 0 stands for the rest of the file.
    const size = short === 1 ? Number(head.getBigUint64(8)) : short || length - at;
    if (size < (short === 1 ? 16 : 8) || at + size > length) throw new RangeError("a wrong length");
    if (head.getUint32(4) === MOOV) {
      if (size > MOST_MOOV) throw new RangeError("a moov of that size");
      const moov = new DataView((await readPart(file, at, at + size)).buffer);
      for (let i = 8; i + 16 <= moov.byteLength; i++) {
        if (moov.getUint32(i) === HDLR && moov.getUint32(i + 12) === SOUN) return true;
      }
      return false;
    }
    at += size;
  }
  throw new RangeError("no moov");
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
    if (!isThere) return why;
    const result = `file://${target}`;
    const made = await converter.look(result);
    const isWhole =
      made.durationMillis > facts.durationMillis - 500 &&
      Math.min(made.width, made.height) >= Math.min(width, height) - 2 &&
      ((await hasSound(result, new File(result).size)) || !(await hasSound(uri, size)));
    return isWhole ? "converted" : why;
  } catch {
    return why;
  } finally {
    runs = false;
    clearInterval(watch);
    signal.removeEventListener("abort", stop);
  }
}
