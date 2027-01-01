// Feeds a media element with the segments of one recording through Media
// Source Extensions. The element never gets an address of the network: each
// segment is downloaded and checked first, and then handed over as bytes.
// The app and the admin app share it, and it brings no client core with it.

import { choiceOf, linesOf, mostLines, type Quality, SHARE, type Size } from "./choice.ts";
import type { DerivedObject } from "./core.ts";
import type { DownloadResult } from "./download.ts";
import type { Playback, PlaybackResult, Versions } from "./playback.ts";
import { refusal } from "./refusal.ts";

export { linesOf, type Quality, type Wish } from "./choice.ts";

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

interface ReadyRecording {
  readonly kind: "ready";
  readonly versions: Versions;
  readonly load: LoadObject;
  /** How loud each part of a sound is, from 0 to 255, if the hub says so. Nobody signed them. */
  readonly peaks: Uint8Array | null;
}

export type RecordingRead =
  | ReadyRecording
  | { readonly kind: "failed"; readonly failure: RecordingFailure };

/** What to play, asked for once it is to play, or the address of a file of this device. */
export type OpenRecording = ((signal: AbortSignal) => Promise<RecordingRead>) | string;

type FailedDownload = Extract<DownloadResult, { ok: false }>;

/** Whether providers answered, and none with the bytes. Another version may still play. */
export const isMissing = ({ attempts }: FailedDownload) =>
  attempts.length > 0 &&
  attempts.every((attempt) => refusal(attempt) || /_mismatch$/.test(attempt.outcome));

/** What a failed download of a playlist or a segment says to a person. */
export function downloadFailure(result: FailedDownload): RecordingFailure {
  if (result.reason === "unsupported_platform") return "platform";
  const outcomes = result.attempts.map(({ outcome, status }) =>
    status === 404 ? "missing" : outcome,
  );
  // The hub's relay alone says so: a provider asks nobody who they are.
  if (result.attempts.some(({ status }) => status === 401)) return "signed_in_only";
  // A provider that could not be reached may answer later, so it wins.
  if (outcomes.some((one) => ["network", "timeout", "status"].includes(one))) return "unreachable";
  if (outcomes.some((one) => /_mismatch$/.test(one))) return "altered";
  return outcomes.includes("missing") ? "missing" : "unreachable";
}

/** What `readPlayback` answered, with `load` for what it names. */
export function recordingRead(
  result: PlaybackResult,
  load: LoadObject,
  peaks: Uint8Array | null = null,
): RecordingRead {
  switch (result.kind) {
    case "ready":
      return { kind: "ready", versions: result.versions, load, peaks };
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

/** The same for who spares data: the next piece and no more, for a person may stop any moment. */
export const SPARING_AHEAD = 6;

/** Tells the feed of an element that another quality was chosen. */
const CHOSEN = "whitespace-quality";

/** What plays in a player. */
export interface Feed {
  /** Takes the recording off the player and stops every download. */
  detach(): void;
  /** Goes on in another quality. A number of lines takes the place of what is loaded, a wish does not. */
  choose(quality: Quality): void;
}

/** With less than this many seconds left, a piece that is late gives way to a smaller one. */
const LAST = 2;

/** A piece of the recording on the element's timeline. Each version has a segment for it. */
interface Piece {
  readonly place: number;
  readonly start: number;
  readonly end: number;
}

/** The first piece to load for a player at `at` that holds `held`, if one of the next `ahead` seconds is missing. */
function nextPiece(
  pieces: readonly Piece[],
  at: number,
  held: TimeRanges | null,
  ahead: number,
): Piece | undefined {
  // By its middle: the edges of what the browser holds differ from a
  // playlist's times by a frame.
  const holds = ({ start, end }: Piece) =>
    held !== null &&
    Array.from({ length: held.length }).some(
      (_, i) => held.start(i) <= (start + end) / 2 && (start + end) / 2 <= held.end(i),
    );
  return pieces.find((one) => one.end > at && one.start < at + ahead && !holds(one));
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
  /** As `isMissing` says. */
  readonly missing: boolean;
  constructor(failure: RecordingFailure, missing = false) {
    super(failure);
    this.failure = failure;
    this.missing = missing;
  }
}

/** The pixels a video in `element` can use. More than two for each CSS pixel, nobody sees. */
function boxOf(element: HTMLVideoElement): Size {
  // Until it shows a picture, the poster stands in its place, in the nearest
  // element around both that has a size.
  let box: HTMLElement = element;
  while (box.clientWidth === 0 && box.parentElement !== null) box = box.parentElement;
  const pixels = Math.min(globalThis.devicePixelRatio, 2);
  return { width: box.clientWidth * pixels, height: box.clientHeight * pixels };
}

const typeOf = ({ codecs }: Playback) => `video/mp4; codecs="${codecs}"`;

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
): Feed {
  const heard = new AbortController();
  const { signal } = heard;
  const loaded = () => {
    begins(0);
    element.currentTime = from();
  };
  element.addEventListener("loadedmetadata", loaded, { signal });
  element.addEventListener("error", () => failed("platform"), { signal });
  element.src = address;
  const detach = () => {
    heard.abort();
    empty(element);
  };
  return { detach, choose: () => undefined };
}

/**
 * Attaches a recording to `element` and keeps its buffer filled while it
 * plays, from `from` seconds after its beginning. `begins` hears where that
 * is on the element's timeline. The source is attached before this returns, so a `play()`
 * in the same press counts as the person's. `failed` hears at most once why
 * it cannot go on.
 *
 * Of several versions it plays what `choiceOf` says for `quality`. A version
 * with a missing or altered piece is left out while another
 * remains. In a browser that cannot change, the one it began with plays on.
 */
export function attach(
  element: HTMLVideoElement,
  open: OpenRecording,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure) => void,
  quality: Quality = "automatic",
): Feed {
  if (typeof open === "string") return attachFile(element, open, from, begins, failed);
  const heard = new AbortController();
  // Chromium says of an element that failed that it is paused, with no event.
  let plays = false;
  for (const event of ["play", "pause"]) {
    element.addEventListener(event, () => (plays = event === "play"), { signal: heard.signal });
  }
  let chosen = quality;
  const wanted = () => chosen;
  let begin = 0;
  const began = (at: number) => {
    begin = at;
    begins(at);
  };
  let detach = attachSource(element, open, wanted, from, began, (failure, unchanged) => {
    if (unchanged === null) return failed(failure);
    const { currentTime, playbackRate } = element;
    let at = currentTime - begin;
    const load: LoadObject = async (object, signal) => {
      const result = await unchanged.load(object, signal);
      // Until it has a source, the element keeps the place of a jump. Then it may forget it.
      if (element.readyState === element.HAVE_NOTHING) at = element.currentTime - begin;
      return result;
    };
    detach();
    const again = async () => ({ ...unchanged, load });
    detach = attachSource(element, again, wanted, () => at, began, failed);
    Object.assign(element, { currentTime, playbackRate });
    if (plays) element.play().catch(() => undefined);
  });
  return {
    detach: () => {
      heard.abort();
      detach();
    },
    choose: (next) => {
      chosen = next;
      element.dispatchEvent(new Event(CHOSEN));
    },
  };
}

/**
 * `attach` for what is not a file of this device. `failed` hears beside the
 * reason what still plays if the browser failed at a change of version.
 */
function attachSource(
  element: HTMLVideoElement,
  open: Exclude<OpenRecording, string>,
  quality: () => Quality,
  from: () => number,
  begins: (at: number) => void,
  failed: (failure: RecordingFailure, unchanged: ReadyRecording | null) => void,
): () => void {
  const Source = globalThis.ManagedMediaSource ?? globalThis.MediaSource;
  if (Source === undefined) {
    failed("platform", null);
    return () => undefined;
  }
  const stop = new AbortController();
  const source = new Source();
  const address = URL.createObjectURL(source);
  const opened = next(source, ["sourceopen"], stop.signal);
  // Safari opens a managed source only without playback on other devices.
  element.disableRemotePlayback = true;
  element.src = address;
  let unchanged: ReadyRecording | null = null;

  const feed = async () => {
    const read = await open(stop.signal).catch(() => {
      throw new Failed("unreachable");
    });
    await opened;
    if (stop.signal.aborted) return;
    if (read.kind === "failed") throw new Failed(read.failure);
    const [first, ...others] = read.versions.filter((one) => Source.isTypeSupported(typeOf(one)));
    if (first === undefined) throw new Failed("platform");
    const buffer = source.addSourceBuffer(typeOf(first));
    const begun = quality();
    const choice = choiceOf(
      [first, ...others],
      begun,
      mostLines(screen, matchMedia("(pointer: coarse)").matches),
    );
    /** The version whose initialisation segment the buffer got last, and `null` once its type changed. */
    let fed: Playback | null = null;
    /** The lines of what the buffer got last for each piece. */
    const given = new Map<number, number>();
    /** Whether what the buffer holds gives way to the next piece that arrives. */
    let stale = false;

    const load = async (object: DerivedObject, signal: AbortSignal) => {
      const result = await read.load(object, signal);
      if (result.ok || signal.aborted) return result.ok ? result.bytes : null;
      throw new Failed(downloadFailure(result), isMissing(result));
    };
    /** Pieces that were handed over, and are still not held as far as the playlist says they last. */
    const short = new Set<Piece>();
    /** Hands `loaded` over once there is room. Answers `false` if `signal` aborted before. */
    const append = async (loaded: Uint8Array, signal: AbortSignal) => {
      const bytes = loaded.slice().buffer;
      for (;;) {
        try {
          buffer.appendBuffer(bytes);
          break;
        } catch (error) {
          if (!(error instanceof DOMException && error.name === "QuotaExceededError")) throw error;
        }
        // Full. The browser drops what was played once it has moved on.
        await next(element, ["timeupdate", "seeking"], signal);
        if (signal.aborted) return false;
      }
      await next(buffer, ["updateend"], stop.signal);
      return true;
    };
    /** Loads the segment of `version` at `place` and hands it over, unless `signal` aborted meanwhile. */
    const put = async (version: Playback, place: number, signal: AbortSignal) => {
      const segment = version.segments[place];
      if (segment === undefined) return;
      const asked = performance.now();
      // One that fails ends the other.
      const both = new AbortController();
      signal.addEventListener("abort", () => both.abort(), { signal: both.signal });
      const [init, media] = await Promise.all([
        fed === version ? null : load(version.init, both.signal),
        load(segment.object, both.signal),
      ]).finally(() => both.abort());
      if (media === null || signal.aborted) return;
      choice.arrived(media.length, (performance.now() - asked) / 1000);
      if (stale) {
        stale = false;
        short.clear();
        given.clear();
        buffer.remove(0, Number.POSITIVE_INFINITY);
        await next(buffer, ["updateend"], stop.signal);
        if (signal.aborted) return;
      }
      if (init !== null) {
        if (fed !== null) unchanged ??= { ...read, versions: [fed] };
        if (unchanged !== null) buffer.changeType(typeOf(version));
        fed = null;
        if (!(await append(init, signal))) return;
        fed = version;
      }
      if (signal.aborted) return;
      given.set(place, linesOf(version));
      await append(media, signal);
    };
    /** `put` of the version to choose, and of another one if that has no such piece. */
    const putBest = async (place: number, ahead: number, signal: AbortSignal) => {
      while (!signal.aborted) {
        const version = choice.next(ahead, boxOf(element));
        try {
          return await put(version, place, signal);
        } catch (error) {
          if (!(error instanceof Failed && error.missing && choice.leaveOut(version))) throw error;
        }
      }
    };
    const [start] = first.segments;
    for (let isIn = false; !isIn; ) {
      const leave = new AbortController();
      const patience = setTimeout(() => choice.late() && leave.abort(), start.end * SHARE * 1000);
      stop.signal.addEventListener("abort", () => leave.abort(), { signal: leave.signal });
      await putBest(0, 0, leave.signal).finally(() => clearTimeout(patience));
      if (stop.signal.aborted) return;
      isIn = !leave.signal.aborted;
      leave.abort();
    }
    // A playlist counts from 0 and the media from a time of its own, which
    // only the first segment tells.
    const zero = buffer.buffered.start(0);
    const pieces = first.segments.map(
      ({ start, end }, place): Piece => ({ place, start: zero + start, end: zero + end }),
    );
    const last = Math.max(...pieces.map(({ start }) => start));
    source.duration = Math.max(...pieces.map(({ end }) => end), buffer.buffered.end(0));
    begins(zero + first.start);
    element.currentTime = zero + first.start + from();
    const missing = () =>
      nextPiece(
        pieces.filter((one) => !short.has(one)),
        element.currentTime,
        stale ? null : buffer.buffered,
        quality() === "sparing" ? SPARING_AHEAD : AHEAD,
      );
    const chosen = () => {
      const wanted = quality();
      choice.choose(wanted);
      // After the end it plays from the start again.
      const isOther = ({ place, end }: Piece) =>
        (element.ended || end > element.currentTime) && (given.get(place) ?? wanted) !== wanted;
      stale = typeof wanted === "number" && pieces.some(isOther);
    };
    element.addEventListener(CHOSEN, chosen, { signal: stop.signal });
    // Somebody may have chosen while the first piece was on its way.
    if (quality() !== begun) chosen();
    while (!stop.signal.aborted) {
      if (element.error !== null) throw new Failed("platform");
      const wanted = missing();
      if (wanted === undefined) {
        const { length } = buffer.buffered;
        const end = length === 0 ? 0 : buffer.buffered.end(length - 1);
        if (source.readyState === "open" && end > last) source.endOfStream();
        await next(element, ["timeupdate", "seeking", "error", CHOSEN], stop.signal);
        continue;
      }
      // A jump to elsewhere gives up the download it no longer needs.
      const leave = new AbortController();
      const { signal } = leave;
      const moved = () => {
        if (missing() !== wanted) leave.abort();
      };
      const ahead = () => wanted.start - element.currentTime;
      const hurry = () => {
        if (!element.paused && ahead() < LAST && choice.late()) leave.abort();
        else element.addEventListener("timeupdate", hurry, { signal });
      };
      const patience = setTimeout(hurry, (wanted.end - wanted.start) * SHARE * 1000);
      element.addEventListener("seeking", moved, { signal });
      element.addEventListener(CHOSEN, () => leave.abort(), { signal });
      stop.signal.addEventListener("abort", () => leave.abort(), { signal });
      try {
        await putBest(wanted.place, ahead(), signal);
        if (!signal.aborted && missing() === wanted) short.add(wanted);
      } finally {
        clearTimeout(patience);
        leave.abort();
      }
    }
  };
  feed().catch((error: unknown) => {
    if (stop.signal.aborted) return;
    // Whatever else the browser throws here says that it cannot play this.
    const failure = error instanceof Failed ? error.failure : "platform";
    failed(failure, failure === "platform" ? unchanged : null);
  });

  return () => {
    stop.abort();
    empty(element);
    URL.revokeObjectURL(address);
  };
}
