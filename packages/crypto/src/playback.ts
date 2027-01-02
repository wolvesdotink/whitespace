// What a player may load for a video or a recording of a post: the hub's
// playlists, checked line by line before anything they name is fetched
// (storage protocol section 9.3), as the list of segments to play.

import { fromBase64 } from "./bytes.ts";
import type { DerivedObject } from "./core.ts";
import type { DownloadResult } from "./download.ts";

/** A segment and the time it covers, in seconds on the timeline of its media. */
export interface PlaybackSegment {
  readonly object: DerivedObject;
  readonly start: number;
  readonly end: number;
}

/** One version of a video, or a recording, ready to feed to a source buffer. */
export interface Playback {
  /** The most bits a second it takes, as the hub states it. */
  readonly bandwidth: number;
  /** The size in pixels, as shown. 0 for sound. */
  readonly width: number;
  readonly height: number;
  /** The parameter `codecs` of its MIME type, as the hub states it. */
  readonly codecs: string;
  /** Where playing begins on the timeline: what lies before is not part of the recording. */
  readonly start: number;
  /** The playlist it was read from, for a player that reads one itself. */
  readonly playlist: DerivedObject;
  /** The initialisation segment, which goes before every other one. */
  readonly init: DerivedObject;
  readonly segments: readonly [PlaybackSegment, ...PlaybackSegment[]];
}

export type Versions = readonly [Playback, ...Playback[]];

export type PlaybackResult =
  /** The versions that may play, the smallest picture first and the original last, with the same times in all. */
  | { readonly kind: "ready"; readonly versions: Versions }
  /** A playlist did not arrive, or not as the hub signed it. */
  | { readonly kind: "failed"; readonly result: Extract<DownloadResult, { ok: false }> }
  /** A playlist breaks section 9.3, or asks for what this loader cannot play. */
  | { readonly kind: "rejected" };

/**
 * Tags that name no resource and change nothing for a list of whole
 * segments. Every tag that is neither here nor read below rejects the
 * playlist, whether section 9.3 forbids it or allows it to a player that
 * can do more: byte ranges, gaps, discontinuities, other renditions.
 */
const PLAIN =
  /^#EXT(?:M3U|-X-(?:INDEPENDENT-SEGMENTS|ENDLIST|PLAYLIST-TYPE:VOD|(?:VERSION|TARGETDURATION|MEDIA-SEQUENCE|BITRATE):\d+|PROGRAM-DATE-TIME:[\dTZ:.+-]+))$/;

const STREAM = /^#EXT-X-STREAM-INF:(?!.*URI=)(?=.*\bCODECS="([\w.,]+)")(?:.*,)?BANDWIDTH=(\d+)/;
const RESOLUTION = /,RESOLUTION=(\d+)x(\d+)/;
const START = /^#EXT-X-START:TIME-OFFSET=(\d+(?:\.\d+)?)(?:,PRECISE=(?:YES|NO))?$/;
const MAP = /^#EXT-X-MAP:URI="([0-9a-f]{66})"$/;
const SEGMENT = /^#EXTINF:(\d+(?:\.\d+)?),/;

class Rejected extends Error {}

/** The tags and URI lines of a playlist, without blank lines and comments. */
function linesOf(bytes: Uint8Array): string[] {
  const lines = new TextDecoder().decode(bytes).split(/\r?\n/);
  if (lines[0] !== "#EXTM3U") throw new Rejected();
  return lines.filter((line) => line !== "" && (line.startsWith("#EXT") || !line.startsWith("#")));
}

/** What a multivariant playlist says of a version. */
type Variant = Pick<Playback, "codecs" | "bandwidth" | "width" | "height" | "playlist">;

/** The versions a multivariant playlist names, in its order. */
function variantsOf(
  lines: readonly string[],
  playlist: (uri: string) => DerivedObject,
): readonly Variant[] {
  const variants: Variant[] = [];
  let stream: Omit<Variant, "playlist"> | undefined;
  for (const line of lines) {
    const [, codecs, bandwidth] = STREAM.exec(line) ?? [];
    if (stream !== undefined) {
      variants.push({ ...stream, playlist: playlist(line) });
      stream = undefined;
    } else if (codecs !== undefined) {
      const [, width = 0, height = 0] = RESOLUTION.exec(line) ?? [];
      const size = { width: Number(width), height: Number(height) };
      stream = { codecs, bandwidth: Number(bandwidth), ...size };
    } else if (!PLAIN.test(line)) throw new Rejected();
  }
  if (stream !== undefined || variants.length === 0) throw new Rejected();
  return variants;
}

function playbackOf(
  lines: readonly string[],
  variant: Variant,
  segment: (uri: string) => DerivedObject,
): Playback {
  let start = 0;
  let init: DerivedObject | undefined;
  let duration: number | undefined;
  let end = 0;
  const segments: PlaybackSegment[] = [];
  for (const line of lines) {
    const [map, begin, length] = [MAP.exec(line)?.[1], START.exec(line)?.[1], SEGMENT.exec(line)];
    if (map !== undefined && init === undefined) init = segment(map);
    else if (begin !== undefined) start = Number(begin);
    else if (length !== null && duration === undefined) duration = Number(length[1]);
    else if (!line.startsWith("#") && duration !== undefined) {
      segments.push(Object.freeze({ object: segment(line), start: end, end: end + duration }));
      end += duration;
      duration = undefined;
    } else if (!PLAIN.test(line)) throw new Rejected();
  }
  const [first, ...rest] = segments;
  const whole = lines.at(-1) === "#EXT-X-ENDLIST" && start < end;
  if (init === undefined || first === undefined || !whole) throw new Rejected();
  return Object.freeze({ ...variant, start, init, segments: [first, ...rest] as const });
}

/** What `read` makes of a playlist, or `null` if that breaks a rule. */
function unlessRejected<T>(read: () => T): T | null {
  try {
    return read();
  } catch (error: unknown) {
    if (error instanceof Rejected) return null;
    throw error;
  }
}

const timesOf = ({ start, segments }: Playback) =>
  [start, ...segments.map(({ end }) => end)].join();

/** How many values the peaks of a sound have. */
const PEAKS = 200;

/**
 * The `peaks` the hub gave for a sound, or `null` for none and for anything
 * else than peaks: they are a decoration, without which the sound still plays.
 */
export function peaksOf(text: string | null | undefined): Uint8Array | null {
  try {
    const peaks = fromBase64(text ?? "");
    return peaks.length === PEAKS ? peaks : null;
  } catch {
    return null;
  }
}

/**
 * Reads the playlists among `objects`, which `ViewerState.verifyDerivation`
 * gave for one original, and answers what to play. `load` fetches an object
 * and checks its size and content id, as `downloadImage` does. Every URI of
 * a playlist must be the content id of an entry of `objects` of the right
 * kind, and no segment is fetched here.
 *
 * The last playlist names the versions, the original's last. A version whose
 * own playlist does not arrive, breaks a rule or has other times is left out
 * while another remains. `which` as `original` answers the original's alone,
 * the only one that no other program made: a moderator judges that one.
 */
export async function readPlayback(
  objects: readonly DerivedObject[],
  load: (object: DerivedObject) => Promise<DownloadResult>,
  which: "every" | "original" = "every",
): Promise<PlaybackResult> {
  const entry = (playlist: boolean) => (uri: string) => {
    const named = objects.find((one) => one.contentId === uri && one.playlist === playlist);
    if (named === undefined) throw new Rejected();
    return named;
  };
  const top = objects.findLast((object) => object.playlist);
  if (top === undefined) return { kind: "rejected" };
  // Alone and first: a provider that is away then fails once, not once for each version.
  const listed = await load(top);
  if (!listed.ok) return { kind: "failed", result: listed };
  const named = unlessRejected(() => variantsOf(linesOf(listed.bytes), entry(true)));
  if (named === null) return { kind: "rejected" };
  const variants = which === "original" ? named.slice(-1) : named;
  const loaded = await Promise.all(
    variants.map(async (variant) => ({ variant, result: await load(variant.playlist) })),
  );
  const read = loaded.flatMap(({ variant, result }) => {
    if (!result.ok) return [];
    return unlessRejected(() => playbackOf(linesOf(result.bytes), variant, entry(false))) ?? [];
  });
  const times = read.slice(-1).map(timesOf);
  const [first, ...others] = read
    .filter((version) => times.includes(timesOf(version)))
    // By the picture and not by the bytes: a hard video can take more in 720 lines than its
    // original does. Of two with as many lines the original stays the last.
    .sort((a, b) => Math.min(a.width, a.height) - Math.min(b.width, b.height));
  if (first !== undefined) return { kind: "ready", versions: [first, ...others] };
  for (const { result } of loaded) if (!result.ok) return { kind: "failed", result };
  return { kind: "rejected" };
}
