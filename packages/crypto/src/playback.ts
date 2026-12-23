// What a player may load for a video or a recording of a post: the hub's
// playlists, checked line by line before anything they name is fetched
// (storage protocol section 9.3), as the list of segments to play.

import type { DerivedObject } from "./core.ts";
import type { DownloadResult } from "./download.ts";

/** A segment and the time it covers, in seconds on the timeline of its media. */
export interface PlaybackSegment {
  readonly object: DerivedObject;
  readonly start: number;
  readonly end: number;
}

/** One rendition, ready to feed to a source buffer. */
export interface Playback {
  /** The parameter `codecs` of its MIME type, as the hub states it. */
  readonly codecs: string;
  /** Where playing begins on the timeline: what lies before is not part of the recording. */
  readonly start: number;
  /** The initialisation segment, which goes before every other one. */
  readonly init: DerivedObject;
  readonly segments: readonly [PlaybackSegment, ...PlaybackSegment[]];
}

export type PlaybackResult =
  | { readonly kind: "ready"; readonly playback: Playback }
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

const STREAM = /^#EXT-X-STREAM-INF:(?!.*URI=).*\bCODECS="([\w.,]+)"/;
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

/** The one rendition a multivariant playlist names, or `null` for a playlist of segments. */
function variantOf(lines: readonly string[]): { codecs: string; uri: string } | null {
  const at = lines.findIndex((line) => line.startsWith("#EXT-X-STREAM-INF"));
  if (at < 0) return null;
  const codecs = STREAM.exec(lines[at] ?? "")?.[1];
  const uri = lines[at + 1];
  const others = lines.filter((_, i) => i !== at && i !== at + 1);
  if (codecs === undefined || uri === undefined || !others.every((line) => PLAIN.test(line))) {
    throw new Rejected();
  }
  return { codecs, uri };
}

function playbackOf(
  lines: readonly string[],
  codecs: string,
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
  return Object.freeze({ codecs, start, init, segments: [first, ...rest] as const });
}

/**
 * Reads the playlists among `objects`, which `ViewerState.verifyDerivation`
 * gave for one original, and answers what to play. `load` fetches an object
 * and checks its size and content id, as `downloadImage` does. Every URI of
 * a playlist must be the content id of an entry of `objects` of the right
 * kind, and nothing it names is fetched here.
 */
export async function readPlayback(
  objects: readonly DerivedObject[],
  load: (object: DerivedObject) => Promise<DownloadResult>,
): Promise<PlaybackResult> {
  const playlists = objects.filter((object) => object.playlist);
  const loaded = await Promise.all(playlists.map(load));
  const texts = new Map<string, Uint8Array>();
  for (const [index, result] of loaded.entries()) {
    if (!result.ok) return { kind: "failed", result };
    texts.set(playlists[index]?.contentId ?? "", result.bytes);
  }
  try {
    for (const bytes of texts.values()) {
      const variant = variantOf(linesOf(bytes));
      if (variant === null) continue;
      const media = texts.get(variant.uri);
      if (media === undefined) break;
      const playback = playbackOf(linesOf(media), variant.codecs, (uri) => {
        const named = objects.find((object) => object.contentId === uri && !object.playlist);
        if (named === undefined) throw new Rejected();
        return named;
      });
      return { kind: "ready", playback };
    }
  } catch (error: unknown) {
    if (!(error instanceof Rejected)) throw error;
  }
  return { kind: "rejected" };
}
