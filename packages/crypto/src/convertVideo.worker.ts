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

/** What the key pictures of a still screen take, however few bytes the source has for it. */
const MIN_BITRATE = 250_000;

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
  const { micros, places, sizes, times: shown, keys, codec, colour } = video;
  // The codes of PQ and HLG.
  const isHdr = [16, 18].includes(colour[1] ?? 0);
  const isBright = isHdr || video.deep;
  if (isBright && !showsHdr()) return null;
  // The picture that is on the screen as the video starts, and all after it.
  const first = shown.reduce((last, time) => (time <= 0 && time > last ? time : last), -Infinity);
  // One after the end is only there for others that need it.
  const isShown = (time: number) => time >= first && time < micros;
  const wanted = shown.filter(isShown).length;
  const rate = wanted / (micros / 1e6);
  // Phones record a little above the round number.
  const thins = rate > PICTURES_PER_SECOND + 1;

  const { width, height } = fitted(video.width, video.height);
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d", { alpha: false });
  const sourceBits = sizes.reduce((sum, size) => sum + size, 0) * 8;
  const twice = Math.max(MIN_BITRATE, (2 * sourceBits) / (micros / 1e6));
  const bitrate = Math.floor(Math.min(VIDEO_BITRATE, twice));
  const encoding = await encoderConfig(width, height, bitrate, Math.min(rate, PICTURES_PER_SECOND));
  if (context === null || encoding === null) return null;
  const hardwareAcceleration = await rightDecoder(encoding);
  if (hardwareAcceleration === null) return null;
  const decoding: VideoDecoderConfig = {
    ...{ codec, description: new Uint8Array(video.description), hardwareAcceleration },
    ...{ codedWidth: video.width, codedHeight: video.height },
    ...coloursBeside(colour),
  };
  // It rejects colours that it has no name for.
  const answered = await VideoDecoder.isConfigSupported(decoding).catch(() => null);
  if (!answered?.supported) return null;
  context.imageSmoothingQuality = "high";

  const made: Record<"sizes" | "times", number[]> = { sizes: [], times: [] };
  const asDrawn = isBright ? painted(width, height) : painted(video.width, video.height);
  const inRgb = await matrixOf(encoding, asDrawn, hardwareAcceleration);
  const inYuv = isBright
    ? null
    : await matrixOf(encoding, numbered(video.width, video.height, "bt709"), hardwareAcceleration);
  let matrix: Matrix | null = null;
  let [written, seen, sent, percent] = [0, 0, 0, 0];
  let [lastKept, lastKey] = [-Infinity, -Infinity];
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
      if (config?.description !== undefined) stated ??= config;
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
  const take = guarded((frame: VideoFrame) => {
    if (!isShown(frame.timestamp)) return;
    if (isHdr && !/^(pq|hlg)$/.test(frame.colorSpace.transfer ?? "")) {
      throw new Error("the decoder does not know the colours");
    }
    seen += 1;
    // At 120 and 240 a second each second or fourth one is left.
    if (thins && frame.timestamp - lastKept < 0.9e6 / PICTURES_PER_SECOND) return;
    lastKept = frame.timestamp;
    const timestamp = Math.max(0, frame.timestamp);
    const isRgb = isBright || /^(RGB|BGR)/.test(frame.format ?? "");
    matrix = isRgb ? inRgb : inYuv;
    if (matrix === null || (matrix !== "bt709" && !isRgb))
      throw new Error("the encoder changes the picture");
    // The encoder makes the picture smaller. The canvas brings HDR into normal range.
    if (isBright) context.drawImage(frame, 0, 0, width, height);
    const picture = new VideoFrame(isBright ? canvas : frame, { timestamp });
    try {
      const keyFrame = timestamp - lastKey >= KEY_EVERY;
      if (keyFrame) lastKey = timestamp;
      encoder.encode(picture, { keyFrame });
      sent += 1;
    } finally {
      picture.close();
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
  // No room is for the person to mend, and so is a file that is gone. Anything
  // else this browser cannot do.
  if (isNamed(fault, "QuotaExceededError")) throw fault;
  if (isNamed(fault, "NotReadableError")) throw new Error("unreadable");
  const { description, colorSpace } = stated ?? {};
  const isWhole = seen === wanted && made.sizes.length === sent;
  if (fault !== undefined || !isWhole || description === undefined) return null;
  return {
    ...{ sourceLength, width, height, description: mended(bytesOf(description)) },
    colour: matrix === "smpte170m" ? Uint16Array.of(1, 1, 6, 0) : coloursOf(colorSpace),
    sizes: Uint32Array.from(made.sizes),
    times: Float64Array.from(made.times),
  };
}

const isNamed = (fault: unknown, name: string) =>
  fault instanceof DOMException && fault.name === name;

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

/** How a colour becomes the numbers of a video: as in HD, or as in older and smaller pictures. */
type Matrix = "bt709" | "smpte170m";

const MATRICES: readonly Matrix[] = ["bt709", "smpte170m"];

/**
 * Red and green, and below them blue and grey: as light, and as the numbers of each
 * matrix. They are pale, since the wrong matrix only makes a strong colour stronger
 * than a screen shows. Of these it moves the green by 22 of 255.
 */
const PAINTS = [
  [192, 64, 64],
  [64, 192, 64],
  [64, 64, 192],
  [192, 192, 192],
] as const;
const NEAR = 10;
const NUMBERS: Readonly<Record<Matrix, readonly (readonly number[])[]>> = {
  bt709: [
    [94, 150, 79, 181],
    [115, 85, 184, 128],
    [184, 77, 123, 128],
  ],
  smpte170m: [
    [104, 135, 83, 181],
    [109, 91, 184, 128],
    [184, 81, 119, 128],
  ],
};

function painted(width: number, height: number): VideoFrame {
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d", { alpha: false });
  for (const [place, paint] of PAINTS.entries()) {
    if (context === null) break;
    context.fillStyle = `rgb(${paint})`;
    context.fillRect((place % 2) * (width / 2), place < 2 ? 0 : height / 2, width / 2, height / 2);
  }
  return new VideoFrame(canvas, { timestamp: 0 });
}

function numbered(width: number, height: number, matrix: Matrix): VideoFrame {
  const [codedWidth, codedHeight] = [width + (width % 2), height + (height % 2)];
  const planes = new Uint8Array((codedWidth * codedHeight * 3) / 2);
  let at = 0;
  for (const [plane, numbers] of NUMBERS[matrix].entries()) {
    const [across, down] =
      plane === 0 ? [codedWidth, codedHeight] : [codedWidth / 2, codedHeight / 2];
    for (let row = 0; row < down; row++) {
      const left = row < down / 2 ? 0 : 2;
      planes.fill(numbers[left] ?? 0, at, at + across / 2);
      planes.fill(numbers[left + 1] ?? 0, at + across / 2, at + across);
      at += across;
    }
  }
  const colorSpace = { primaries: "bt709", transfer: "bt709", matrix: "bt709" } as const;
  return new VideoFrame(planes, {
    ...{ format: "I420", codedWidth, codedHeight, timestamp: 0 },
    colorSpace: { ...colorSpace, fullRange: false },
  });
}

/** The four colours of `picture`, which this closes, after the encoder and a decoder. */
async function roundTrip(
  encoding: VideoEncoderConfig,
  picture: VideoFrame,
  hardwareAcceleration: HardwareAcceleration,
): Promise<number[]> {
  const canvas = new OffscreenCanvas(4, 4);
  const context = canvas.getContext("2d", { alpha: false });
  const chunks: EncodedVideoChunk[] = [];
  let config: VideoDecoderConfig | undefined;
  const error = () => {};
  const encoder = new VideoEncoder({
    error,
    output: (chunk, about) => {
      chunks.push(chunk);
      config ??= about?.decoderConfig;
    },
  });
  const decoder = new VideoDecoder({
    error,
    output: (frame) => {
      context?.drawImage(frame, 0, 0, 4, 4);
      frame.close();
    },
  });
  try {
    encoder.configure(encoding);
    encoder.encode(picture, { keyFrame: true });
    await encoder.flush();
    if (config?.description === undefined || context === null) throw new Error("no picture");
    const description = mended(bytesOf(config.description));
    decoder.configure({ ...config, description, hardwareAcceleration });
    for (const chunk of chunks) decoder.decode(chunk);
    await decoder.flush();
    const { data } = context.getImageData(0, 0, 4, 4);
    // The corners: a pixel next to the middle mixes two colours.
    return [0, 12, 48, 60].flatMap((at) => [...data.subarray(at, at + 3)]);
  } finally {
    picture.close();
    if (encoder.state !== "closed") encoder.close();
    if (decoder.state !== "closed") decoder.close();
  }
}

const isNear = (some: readonly number[], others: readonly number[]) =>
  some.every((value, at) => Math.abs(value - (others[at] ?? 0)) < NEAR);

/**
 * Which decoders show colours as they are, or `null` if none does. Chrome 159 on
 * Linux took the pictures of a graphics chip from AMD for those of the older matrix.
 * Its frames held the wrong colours then, so nothing but a picture whose colours are
 * known tells. Its own decoder is right, but has no HEVC.
 */
async function rightDecoder(encoding: VideoEncoderConfig): Promise<HardwareAcceleration | null> {
  for (const which of ["no-preference", "prefer-software"] as const) {
    try {
      const known = numbered(encoding.width, encoding.height, "bt709");
      if (isNear(await roundTrip(encoding, known, which), PAINTS.flat())) return which;
    } catch {
      // It has no such decoder.
    }
  }
  return null;
}

/**
 * With which matrix the encoder writes the colours of `picture`, a test picture
 * of the source's size, or `null` if it changes them or does not make the picture
 * smaller. An encoder has to do so and to say which matrix it takes. But Firefox
 * 159 names one and takes the other, and then every player shows wrong colours.
 * What a decoder makes of pictures whose numbers are known tells them apart.
 */
async function matrixOf(
  encoding: VideoEncoderConfig,
  picture: VideoFrame,
  decoder: HardwareAcceleration,
): Promise<Matrix | null> {
  try {
    const seen = await roundTrip(encoding, picture, decoder);
    for (const matrix of MATRICES) {
      const known = numbered(encoding.width, encoding.height, matrix);
      const wanted = await roundTrip(encoding, known, decoder);
      if (isNear(wanted, seen)) return matrix;
    }
  } catch {
    // It cannot encode the picture at all.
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
    // Chrome passes over colours that do not state their range.
    const fullRange = false;
    const normal = green({ primaries: "bt709", transfer: "bt709", matrix: "bt709", fullRange });
    return ["pq", "hlg"].every((transfer) => {
      // @ts-expect-error -- TypeScript's list of colours lacks those of HDR
      const hdr: VideoColorSpaceInit = { primaries: "bt2020", transfer, matrix: "bt2020-ncl" };
      return green({ ...hdr, fullRange }) < normal / 2;
    });
  } catch {
    return false;
  }
}

/** The numbers of ISO/IEC 23091-2 for the names of WebCodecs. */
const PRIMARIES: Readonly<Record<string, number>> = {
  ...{ bt709: 1, bt470bg: 5, smpte170m: 6, bt2020: 9, smpte432: 12 },
};
const TRANSFERS: Readonly<Record<string, number>> = {
  ...{ bt709: 1, smpte170m: 6, linear: 8, "iec61966-2-1": 13, pq: 16, hlg: 18 },
};
const MATRIX_CODES: Readonly<Record<string, number>> = {
  ...{ bt709: 1, bt470bg: 5, smpte170m: 6, "bt2020-ncl": 9 },
};

/** The colours that the encoder states, or nothing if it leaves one out: the parameter set may hold them then. */
function coloursOf(space: VideoColorSpaceInit | undefined): Uint16Array {
  const codes = [
    PRIMARIES[space?.primaries ?? ""],
    TRANSFERS[space?.transfer ?? ""],
    MATRIX_CODES[space?.matrix ?? ""],
    space?.fullRange ? 1 : 0,
  ].filter((code) => code !== undefined);
  return Uint16Array.from(codes.length === 4 ? codes : []);
}

/** The colours that a file states beside its pictures, or nothing if one has no name here. */
function coloursBeside(codes: Uint16Array): { colorSpace?: VideoColorSpaceInit } {
  const [primaries, transfer, matrix] = [PRIMARIES, TRANSFERS, MATRIX_CODES].map((names, at) =>
    Object.keys(names).find((name) => names[name] === codes[at]),
  );
  if (primaries === undefined || transfer === undefined || matrix === undefined) return {};
  // @ts-expect-error -- TypeScript's list of colours lacks those of HDR
  return { colorSpace: { primaries, transfer, matrix, fullRange: codes[3] === 1 } };
}

const bytesOf = (data: AllowSharedBufferSource) =>
  ArrayBuffer.isView(data)
    ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    : new Uint8Array(data);

/**
 * The `avcC` of an encoder. Firefox 159 writes the first byte of each parameter
 * set in it twice, which no decoder reads: 0x67 is the type of the set, and no
 * profile has that number.
 */
function mended(avcc: Uint8Array): Uint8Array {
  if (avcc[8] !== 0x67 || avcc[9] !== 0x67) return avcc;
  const whole = [...avcc.subarray(0, 5)];
  let at = 5;
  for (let list = 0; list < 2; list++) {
    const count = avcc[at] ?? 0;
    whole.push(count);
    at += 1;
    for (let left = count & 0x1f; left > 0; left--) {
      const end = at + 2 + (avcc[at] ?? 0) * 256 + (avcc[at + 1] ?? 0);
      const set = avcc.subarray(at + 3, end);
      whole.push(set.length >> 8, set.length & 0xff, ...set);
      at = end;
    }
  }
  return Uint8Array.from([...whole, ...avcc.subarray(at)]);
}

function isSame(a: VideoDecoderConfig, b: VideoDecoderConfig): boolean {
  if (a.description === undefined || b.description === undefined) return true;
  return String(bytesOf(a.description)) === String(bytesOf(b.description));
}
