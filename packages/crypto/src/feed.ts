// Feeds a media element with the segments of one recording through Media
// Source Extensions. The element never gets an address of the network: each
// segment is downloaded and checked first, and then handed over as bytes.
// The app and the admin app share it, and it brings no client core with it.

import type { DerivedObject } from "./core.ts";
import type { DownloadResult } from "./download.ts";
import type { Playback, PlaybackResult, PlaybackSegment } from "./playback.ts";

/** Why nothing plays. Only `unreachable` can change on another try. */
export type RecordingFailure =
  /** The hub or every provider did not answer with it. */
  | "unreachable"
  /** No provider holds a part of it any more. */
  | "missing"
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

/** What to play, asked for once a person presses play, or the address of a file of this device. */
export type OpenRecording = ((signal: AbortSignal) => Promise<RecordingRead>) | string;

/** What a failed download of a playlist or a segment says to a person. */
function downloadFailure(result: Extract<DownloadResult, { ok: false }>): RecordingFailure {
  if (result.reason === "unsupported_platform") return "platform";
  const outcomes = result.attempts.map(({ outcome, status }) =>
    status === 404 ? "missing" : outcome,
  );
  // A provider that could not be reached may answer later, so it wins.
  if (outcomes.some((one) => ["network", "timeout", "status"].includes(one))) return "unreachable";
  if (outcomes.some((one) => /_mismatch$/.test(one))) return "altered";
  return outcomes.includes("missing") ? "missing" : "unreachable";
}

/** What `readPlayback` answered, with `load` for what it names. */
export function recordingRead(result: PlaybackResult, load: LoadObject): RecordingRead {
  switch (result.kind) {
    case "ready":
      return { kind: "ready", playback: result.playback, load };
    case "failed":
      return { kind: "failed", failure: downloadFailure(result.result) };
    case "rejected":
      return { kind: "failed", failure: "altered" };
  }
}

declare global {
  /** Safari's form of `MediaSource`, the only one an iPhone has. */
  var ManagedMediaSource: typeof MediaSource | undefined;
}

/** How many seconds past the position are loaded. What was played, the browser drops when it needs the room. */
const AHEAD = 30;

/** The first segment to load for a player at `at` that holds `held`, if one is missing. */
function nextSegment(
  segments: readonly PlaybackSegment[],
  at: number,
  held: TimeRanges,
): PlaybackSegment | undefined {
  // By its middle: the edges of what the browser holds differ from a
  // playlist's times by a frame.
  const holds = ({ start, end }: PlaybackSegment) =>
    Array.from({ length: held.length }).some(
      (_, i) => held.start(i) <= (start + end) / 2 && (start + end) / 2 <= held.end(i),
    );
  return segments.find((one) => one.end > at && one.start < at + AHEAD && !holds(one));
}

/** Resolves at the first of `events` on `target`, or once `signal` aborts. */
function next(target: EventTarget, events: readonly string[], signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const heard = new AbortController();
    const done = () => {
      heard.abort();
      resolve();
    };
    for (const event of events) target.addEventListener(event, done, { signal: heard.signal });
    signal.addEventListener("abort", done, { signal: heard.signal });
    if (signal.aborted) done();
  });
}

class Failed extends Error {
  readonly failure: RecordingFailure;
  constructor(failure: RecordingFailure) {
    super(failure);
    this.failure = failure;
  }
}

/** Takes what plays off `element`, which then loads nothing. */
function empty(element: HTMLVideoElement): void {
  element.pause();
  element.removeAttribute("src");
  element.load();
}

/** `attach` for a file of this device at `address`, which the browser reads by itself. */
function attachFile(
  element: HTMLVideoElement,
  address: string,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure) => void,
): () => void {
  const heard = new AbortController();
  const { signal } = heard;
  const loaded = () => {
    begins(0);
    element.currentTime = from();
  };
  element.addEventListener("loadedmetadata", loaded, { signal });
  element.addEventListener("error", () => failed("platform"), { signal });
  element.src = address;
  return () => {
    heard.abort();
    empty(element);
  };
}

/**
 * Attaches a recording to `element` and keeps its buffer filled while it
 * plays, from `from` seconds after its beginning. `begins` hears where that
 * is on the element's timeline. The source is attached before this returns, so a `play()`
 * in the same press counts as the person's. `failed` hears at most once why
 * it cannot go on. The returned function takes the recording off the
 * element and stops every download.
 */
export function attach(
  element: HTMLVideoElement,
  open: OpenRecording,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure) => void,
): () => void {
  if (typeof open === "string") return attachFile(element, open, from, begins, failed);
  const Source = globalThis.ManagedMediaSource ?? globalThis.MediaSource;
  if (Source === undefined) {
    failed("platform");
    return () => undefined;
  }
  const stop = new AbortController();
  const source = new Source();
  const address = URL.createObjectURL(source);
  const opened = next(source, ["sourceopen"], stop.signal);
  // Safari opens a managed source only without playback on other devices.
  element.disableRemotePlayback = true;
  element.src = address;

  const feed = async () => {
    const read = await open(stop.signal).catch(() => {
      throw new Failed("unreachable");
    });
    await opened;
    if (stop.signal.aborted) return;
    if (read.kind === "failed") throw new Failed(read.failure);
    const { codecs, init, start } = read.playback;
    const buffer = source.addSourceBuffer(`video/mp4; codecs="${codecs}"`);
    /** Loads `object` and hands it over, unless `signal` aborted meanwhile. */
    const put = async (object: DerivedObject, signal: AbortSignal) => {
      const result = await read.load(object, signal);
      if (signal.aborted) return;
      if (!result.ok) throw new Failed(downloadFailure(result));
      const bytes = result.bytes.slice().buffer;
      for (;;) {
        try {
          buffer.appendBuffer(bytes);
          break;
        } catch (error) {
          if (!(error instanceof DOMException && error.name === "QuotaExceededError")) throw error;
        }
        // Full. The browser drops what was played once it has moved on.
        await next(element, ["timeupdate", "seeking"], signal);
        if (signal.aborted) return;
      }
      await next(buffer, ["updateend"], stop.signal);
    };
    const [first] = read.playback.segments;
    await put(init, stop.signal);
    await put(first.object, stop.signal);
    if (stop.signal.aborted) return;
    // A playlist counts from 0 and the media from a time of its own, which
    // only the first segment tells.
    const zero = buffer.buffered.start(0);
    const segments = read.playback.segments.map((one) => ({
      object: one.object,
      start: zero + one.start,
      end: zero + one.end,
    }));
    const last = segments.at(-1) ?? first;
    source.duration = Math.max(last.end, buffer.buffered.end(0));
    begins(zero + start);
    element.currentTime = zero + start + from();
    // Handed over, and still not held as far as the playlist says it lasts.
    const short = new Set<PlaybackSegment>();
    const missing = () =>
      nextSegment(
        segments.filter((one) => !short.has(one)),
        element.currentTime,
        buffer.buffered,
      );
    while (!stop.signal.aborted) {
      if (element.error !== null) throw new Failed("platform");
      const wanted = missing();
      if (wanted === undefined) {
        const { length } = buffer.buffered;
        const end = length === 0 ? 0 : buffer.buffered.end(length - 1);
        if (source.readyState === "open" && end > last.start) source.endOfStream();
        await next(element, ["timeupdate", "seeking", "error"], stop.signal);
        continue;
      }
      // A jump to elsewhere gives up the download it no longer needs.
      const leave = new AbortController();
      const { signal } = leave;
      const moved = () => {
        if (missing() !== wanted) leave.abort();
      };
      element.addEventListener("seeking", moved, { signal });
      stop.signal.addEventListener("abort", () => leave.abort(), { signal });
      await put(wanted.object, signal);
      if (!signal.aborted && missing() === wanted) short.add(wanted);
      leave.abort();
    }
  };
  feed().catch((error: unknown) => {
    // Whatever else the browser throws here says that it cannot play this.
    if (!stop.signal.aborted) failed(error instanceof Failed ? error.failure : "platform");
  });

  return () => {
    stop.abort();
    empty(element);
    URL.revokeObjectURL(address);
  };
}
