// Turns a video that the hub refuses, such as one in HEVC, in 4K or in HDR,
// into pictures in H.264 of at most 1080p, with the decoder and the encoder of
// the browser, which use the device's hardware where they can. `ws-video` reads
// the file and later writes the copy. Here the pictures go one by one to a file
// of the origin private file system, and never more than a few are in memory.

import {
  type ConvertAnswer,
  type ConvertJob,
  copyFile,
  type EncodedFile,
  refusalOf,
} from "./cleanCopyJob.ts";
import * as glue from "./generated/ws_ffi.js";

/** As the phone apps do (`apps/mobile/src/recordings/convert.ts`), which say why. */
const VIDEO_BITRATE = 8_000_000;
const PICTURES_PER_SECOND = 60;

/** How many pictures may wait for the decoder, and for the encoder. Each holds up to 12 MB of memory in 4K. */
const QUEUE = 8;

/** Microseconds from one picture where a player can start to the next. */
const KEY_EVERY = 2_000_000;

/** High, Main and Baseline at level 4.2, which is 1080p with 60 pictures a second. */
const PROFILES = ["avc1.64002a", "avc1.4d002a", "avc1.42002a"];

function answer(message: ConvertAnswer): void {
  postMessage(message);
}

self.onmessage = ({ data }: MessageEvent<ConvertJob>) => {
  // As in cleanCopy.worker.ts: the lock says that somebody still wants the file.
  void navigator.locks.request(data.name, async () => {
    answer(await work(data));
    await new Promise(() => {});
  });
};

async function work({ module, source, name, maxDurationSecs }: ConvertJob): Promise<ConvertAnswer> {
  if (typeof VideoDecoder === "undefined" || typeof VideoEncoder === "undefined") {
    return { kind: "unable" };
  }
  let pictures: FileSystemSyncAccessHandle | undefined;
  try {
    const entry = await copyFile(name);
    pictures = await entry.createSyncAccessHandle();
    await glue.default({ module_or_path: module });
    const reader = new FileReaderSync();
    const read = (offset: number, length: number) =>
      new Uint8Array(reader.readAsArrayBuffer(source.slice(offset, offset + length)));
    const files = { sourceLength: source.size, readSource: read, writeCopy: () => {} };
    const video = glue.videoSource(files, maxDurationSecs);
    const [width, height] = video.onItsSide
      ? [video.height, video.width]
      : [video.width, video.height];
    answer({ kind: "shape", width, height });
    const made = await convert(source.size, video, read, pictures);
    pictures.flush();
    pictures.close();
    if (made === null) return { kind: "unable" };
    return { kind: "converted", pictures: await entry.getFile(), encoded: made };
  } catch (error: unknown) {
    if (pictures === undefined) return { kind: "refused", code: "not_written" };
    pictures.close();
    return { kind: "refused", code: refusalOf(error) };
  }
}

/** Writes the pictures of `video` to `file`, or answers `null` if this browser cannot do it rightly. */
async function convert(
  sourceLength: number,
  video: glue.VideoSource,
  read: (offset: number, length: number) => Uint8Array<ArrayBuffer>,
  file: FileSystemSyncAccessHandle,
): Promise<EncodedFile | null> {
  const { micros, places, sizes, times: shown, keys, codec, hdr } = video;
  const isBright = hdr || video.deep;
  if (isBright && !showsHdr()) return null;
  // The picture that is on the screen as the video starts, and all after it.
  const first = shown.reduce((last, time) => (time <= 0 && time > last ? time : last), -Infinity);
  const wanted = shown.filter((time) => time >= first).length;
  const rate = wanted / (micros / 1e6);
  // Phones record a little above the round number.
  const thins = rate > PICTURES_PER_SECOND + 1;

  const { width, height } = fitted(video.width, video.height);
  const isSmaller = width !== video.width || height !== video.height;
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d", { alpha: false });
  const decoding: VideoDecoderConfig = {
    ...{ codec, description: new Uint8Array(video.description) },
    ...{ codedWidth: video.width, codedHeight: video.height },
  };
  const sourceBits = sizes.reduce((sum, size) => sum + size, 0) * 8;
  const bitrate = Math.floor(Math.min(VIDEO_BITRATE, (2 * sourceBits) / (micros / 1e6)));
  const encoding = await encoderConfig(width, height, bitrate, Math.min(rate, PICTURES_PER_SECOND));
  if (context === null || encoding === null) return null;
  if (!(await VideoDecoder.isConfigSupported(decoding)).supported) return null;
  context.imageSmoothingQuality = "high";

  const made = { sizes: [] as number[], times: [] as number[] };
  let [written, seen, percent, lastKept, lastKey] = [0, 0, 0, -Infinity, -Infinity];
  let stated: VideoDecoderConfig | undefined;
  let fault: unknown;
  let wake = () => {};
  const fail = (error: unknown) => {
    fault ??= error;
    wake();
  };
  const guarded =
    <Args extends unknown[]>(run: (...args: Args) => void) =>
    (...args: Args) => {
      try {
        if (fault === undefined) run(...args);
      } catch (error: unknown) {
        fail(error);
      }
      wake();
    };

  const encoder = new VideoEncoder({
    error: fail,
    output: guarded((chunk: EncodedVideoChunk, about?: EncodedVideoChunkMetadata) => {
      const config = about?.decoderConfig;
      if (stated !== undefined && config !== undefined && !isSame(stated, config)) {
        throw new Error("the encoder changed its parameters");
      }
      stated ??= config;
      const bytes = new Uint8Array(chunk.byteLength);
      chunk.copyTo(bytes);
      if (file.write(bytes, { at: written }) !== bytes.length) {
        throw new DOMException("not written", "QuotaExceededError");
      }
      written += bytes.length;
      made.sizes.push(bytes.length);
      made.times.push(chunk.timestamp);
      const now = Math.floor((chunk.timestamp / micros) * 100);
      if (now > percent) {
        percent = now;
        answer({ kind: "progress", share: Math.min(1, now / 100) });
      }
    }),
  });
  const encode = (frame: VideoFrame, timestamp: number) => {
    const keyFrame = timestamp - lastKey >= KEY_EVERY;
    if (keyFrame) lastKey = timestamp;
    encoder.encode(frame, { keyFrame });
  };
  const take = guarded((frame: VideoFrame) => {
    if (frame.timestamp < first) return;
    if (hdr && !/^(pq|hlg)$/.test(frame.colorSpace.transfer ?? "")) {
      throw new Error("the decoder does not know the colours");
    }
    seen += 1;
    // At 120 and 240 a second each second or fourth one is left.
    if (thins && frame.timestamp - lastKept < 0.9e6 / PICTURES_PER_SECOND) return;
    lastKept = frame.timestamp;
    const timestamp = Math.max(0, frame.timestamp);
    if (!isSmaller && !isBright && timestamp === frame.timestamp) {
      encode(frame, timestamp);
      return;
    }
    // Here the browser makes the picture smaller, and brings HDR into normal range.
    context.drawImage(frame, 0, 0, width, height);
    const drawn = new VideoFrame(canvas, { timestamp });
    try {
      encode(drawn, timestamp);
    } finally {
      drawn.close();
    }
  });
  const decoder = new VideoDecoder({
    error: fail,
    output: (frame) => {
      take(frame);
      frame.close();
    },
  });
  decoder.ondequeue = () => wake();
  encoder.ondequeue = () => wake();
  try {
    encoder.configure(encoding);
    decoder.configure(decoding);
    for (const [number, timestamp] of shown.entries()) {
      while (
        fault === undefined &&
        (decoder.decodeQueueSize >= QUEUE || encoder.encodeQueueSize >= QUEUE)
      ) {
        await new Promise<void>((resolve) => {
          wake = resolve;
        });
      }
      if (fault !== undefined) break;
      const data = read(places[number] ?? 0, sizes[number] ?? 0);
      const type = keys[number] === 1 ? "key" : "delta";
      decoder.decode(new EncodedVideoChunk({ type, timestamp, data }));
    }
    if (fault === undefined) await decoder.flush();
    if (fault === undefined) await encoder.flush();
  } catch (error: unknown) {
    fail(error);
  } finally {
    if (decoder.state !== "closed") decoder.close();
    if (encoder.state !== "closed") encoder.close();
  }
  // No room is for the person to mend. Anything else this browser cannot do.
  if (isNoRoom(fault)) throw fault;
  const { description, colorSpace } = stated ?? {};
  if (fault !== undefined || seen !== wanted || description === undefined) return null;
  return {
    ...{ sourceLength, width, height, description: bytesOf(description) },
    colour: coloursOf(colorSpace),
    sizes: Uint32Array.from(made.sizes),
    times: Float64Array.from(made.times),
  };
}

const isNoRoom = (fault: unknown) =>
  fault instanceof DOMException && fault.name === "QuotaExceededError";

/** At most 1920 by 1080 either way round, in the even sides that encoders take. */
function fitted(width: number, height: number) {
  const scale = Math.min(1, 1920 / Math.max(width, height), 1080 / Math.min(width, height));
  const even = (side: number) => Math.max(2, 2 * Math.round((side * scale) / 2));
  return { width: even(width), height: even(height) };
}

async function encoderConfig(width: number, height: number, bitrate: number, framerate: number) {
  for (const codec of PROFILES) {
    const config: VideoEncoderConfig = {
      ...{ codec, width, height, bitrate, framerate },
      // The browser takes the hardware by itself, and its own encoder where that fails.
      hardwareAcceleration: "no-preference",
      bitrateMode: "variable",
      latencyMode: "quality",
      avc: { format: "avc" },
    };
    if ((await VideoEncoder.isConfigSupported(config)).supported) return config;
  }
  return null;
}

/**
 * Whether this browser brings the colours of HDR into normal range as it draws.
 * Firefox takes their numbers for those of normal range, so the picture comes out
 * grey, and says nothing. So this draws one strong red twice: once as HDR, which
 * has next to no green in normal range, and once as it is without.
 */
function showsHdr(): boolean {
  const side = 16;
  const planes = new Uint8Array((side * side * 3) / 2).fill(180);
  planes.fill(110, 0, side * side);
  planes.fill(100, side * side, (side * side * 5) / 4);
  const size = { codedWidth: side, codedHeight: side, timestamp: 0 };
  const green = (colorSpace: VideoColorSpaceInit) => {
    const frame = new VideoFrame(planes, { format: "I420", ...size, colorSpace });
    const context = new OffscreenCanvas(side, side).getContext("2d");
    context?.drawImage(frame, 0, 0);
    frame.close();
    return context?.getImageData(side / 2, side / 2, 1, 1).data[1] ?? 255;
  };
  try {
    const normal = green({ primaries: "bt709", transfer: "bt709", matrix: "bt709" });
    // @ts-expect-error -- TypeScript's list of colours lacks those of HDR
    return green({ primaries: "bt2020", transfer: "hlg", matrix: "bt2020-ncl" }) < normal / 2;
  } catch {
    return false;
  }
}

/** The numbers of ISO/IEC 23091-2 for the names of WebCodecs. */
const PRIMARIES: Readonly<Record<string, number>> = {
  ...{ bt709: 1, bt470bg: 5, smpte170m: 6, bt2020: 9, smpte432: 12 },
};
const TRANSFERS: Readonly<Record<string, number>> = {
  ...{ bt709: 1, smpte170m: 6, linear: 8, "iec61966-2-1": 13 },
};
const MATRICES: Readonly<Record<string, number>> = {
  ...{ bt709: 1, bt470bg: 5, smpte170m: 6, "bt2020-ncl": 9 },
};

/** The colours that the encoder states, or nothing if it leaves one out: the parameter set may hold them then. */
function coloursOf(space: VideoColorSpaceInit | undefined): Uint16Array {
  const codes = [
    PRIMARIES[space?.primaries ?? ""],
    TRANSFERS[space?.transfer ?? ""],
    MATRICES[space?.matrix ?? ""],
    space?.fullRange ? 1 : 0,
  ].filter((code) => code !== undefined);
  return Uint16Array.from(codes.length === 4 ? codes : []);
}

const bytesOf = (data: AllowSharedBufferSource) =>
  ArrayBuffer.isView(data)
    ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    : new Uint8Array(data);

function isSame(a: VideoDecoderConfig, b: VideoDecoderConfig): boolean {
  if (a.description === undefined || b.description === undefined) return true;
  return String(bytesOf(a.description)) === String(bytesOf(b.description));
}
