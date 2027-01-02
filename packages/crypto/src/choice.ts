// Which version of a video the next piece comes from.

import type { Playback, Versions } from "./playback.ts";

/** The share of what the line carries that a version may take. */
export const SHARE = 0.7;

/** Seconds held ahead with which a line that is too slow does not matter yet. */
const ENOUGH = 10;

/** In pixels. */
export type Size = Pick<Playback, "width" | "height">;

/** How somebody wants photos and videos to look, all of them. */
export type Wish = "automatic" | "sparing" | "best";

/** A wish, or for one video the version with this many lines. */
export type Quality = Wish | number;

/** The lines of a version: its shorter side, as people name a video. */
export const linesOf = ({ width, height }: Size): number => Math.min(width, height);

/** The most lines with which a video spares data. */
const SPARING_LINES = 480;

/** With these pixels for each one of the box, at two for a point, a video that spares data still looks right. */
const SPARING_PIXELS = 0.75;

/**
 * The most lines a video plays with by itself: 720 on a phone, also
 * in full screen. A phone is what a finger points at on a `screen` whose
 * shorter side is below 600 CSS pixels. A tablet has more and counts as a desk.
 */
export function mostLines(screen: Size, coarse: boolean): number {
  const phone = coarse && linesOf(screen) < 600;
  return phone ? 720 : Number.POSITIVE_INFINITY;
}

/**
 * Chooses for one playing, as `quality` says:
 *
 * - `automatic` starts with the one of the fewest bytes and goes up to the best
 *   one that the line carries and the box can show. One of more than `lines`
 *   plays only if it is the first.
 * - `sparing` does the same up to the smallest one that still looks right.
 * - `best` starts with the last one, whatever the box shows.
 * - A number of lines stays with that version, however slow the line is.
 *
 * The wishes go down when the line proves too slow, and never up to that
 * version again, so they do not go back and forth.
 */
export function choiceOf(versions: Versions, quality: Quality, lines: number) {
  let left = versions;
  let wanted = quality;
  /** What the line carries, in bits a second, or 0 before the first piece. */
  let rate = 0;
  /** The most bits a second a version may take. */
  let most = 0;
  /** As `most`, below what once proved too much for the line. */
  let limit = Number.POSITIVE_INFINITY;
  let now = versions[0];
  /** The one of the fewest bytes among those on offer, which need not be the smallest picture. */
  let lightest = versions[0];
  /** Those with no more than `highest` lines, up to the first that fills `box`. */
  const filling = (box: Size, highest: number) => {
    // The picture fits into the box, so it fills one side of it.
    const full = left.findIndex((one) => one.width >= box.width || one.height >= box.height);
    return (full < 0 ? left : left.slice(0, full + 1)).filter((one) => linesOf(one) <= highest);
  };
  const shown = (box: Size) => {
    if (wanted === "best") return left;
    if (wanted !== "sparing") return filling(box, lines);
    const { width, height } = box;
    const enough = { width: width * SPARING_PIXELS, height: height * SPARING_PIXELS };
    return filling(enough, Math.min(lines, SPARING_LINES));
  };
  const choose = (next: Quality) => {
    wanted = next;
    limit = Number.POSITIVE_INFINITY;
    most = next === "best" ? Number.POSITIVE_INFINITY : rate * SHARE;
  };
  choose(quality);
  return {
    /** Goes on as `next` says. What the line carried still counts. */
    choose,
    /** The version of the next piece, with `ahead` seconds held and a video of the size `box`. */
    next(ahead: number, box: Size): Playback {
      if (typeof wanted === "number") {
        const lines = wanted;
        now = left.findLast((one) => linesOf(one) <= lines) ?? left[0];
        return now;
      }
      const offered = shown(box);
      lightest = offered.reduce(
        (least, one) => (one.bandwidth < least.bandwidth ? one : least),
        offered[0] ?? left[0],
      );
      const best = () =>
        offered.findLast((one) => one.bandwidth <= Math.min(most, limit)) ?? lightest;
      // Before the first piece nothing is known of the line.
      if (rate > 0 && best().bandwidth > rate && best() !== lightest && ahead < ENOUGH) {
        limit = best().bandwidth - 1;
        most = rate * SHARE;
      } else most = Math.max(most, rate * SHARE);
      now = best();
      return now;
    },
    /** Hears that a piece of `bytes` took `seconds` to arrive. */
    arrived(bytes: number, seconds: number): void {
      const measured = (bytes * 8) / seconds;
      // A slow piece counts at once, and a fast one by half.
      rate = rate === 0 ? measured : Math.min(measured, (rate + measured) / 2);
    },
    /** Hears that a piece is late. Answers whether a smaller one can take its place. */
    late(): boolean {
      if (now === lightest || typeof wanted === "number") return false;
      limit = now.bandwidth - 1;
      // Until a piece arrives, nobody knows what the line still carries.
      [most, rate] = [0, 0];
      return true;
    },
    /** Takes `version` out, unless it is the last. Answers whether it did. */
    leaveOut(version: Playback): boolean {
      const [first, ...others] = left.filter((one) => one !== version);
      if (first !== undefined) left = [first, ...others];
      return first !== undefined;
    },
  };
}
