// Which version of a video the next piece comes from.

import type { Playback, Versions } from "./playback.ts";

/** The share of what the line carries that a version may take. */
export const SHARE = 0.7;

/** Seconds held ahead with which a line that is too slow does not matter yet. */
const ENOUGH = 10;

/** In pixels. */
export type Size = Pick<Playback, "width" | "height">;

/**
 * The most lines a video plays with, by its shorter side: 720 on a phone, also
 * in full screen. A phone is what a finger points at on a `screen` whose
 * shorter side is below 600 CSS pixels. A tablet has more and counts as a desk.
 */
export function mostLines(screen: Size, coarse: boolean): number {
  const phone = coarse && Math.min(screen.width, screen.height) < 600;
  return phone ? 720 : Number.POSITIVE_INFINITY;
}

/**
 * Chooses for one playing. It starts with the first of `versions` and goes up
 * to the best one that the line carries and the box can show. It goes down
 * when the line proves too slow, and never up to that version again, so it
 * does not go back and forth. With `sparing` it stays with the first. One of
 * more than `lines` plays only if it is the first.
 */
export function choiceOf(versions: Versions, sparing: boolean, lines: number) {
  let left = versions;
  /** What the line carries, in bits a second, or 0 before the first piece. */
  let rate = 0;
  /** The most bits a second a version may take. */
  let most = 0;
  /** As `most`, below what once proved too much for the line. */
  let limit = sparing ? 0 : Number.POSITIVE_INFINITY;
  let now = versions[0];
  return {
    /** The version of the next piece, with `ahead` seconds held and a video of the size `box`. */
    next(ahead: number, box: Size): Playback {
      // The picture fits into the box, so it fills one side of it.
      const full = left.findIndex((one) => one.width >= box.width || one.height >= box.height);
      const shown = (full < 0 ? left : left.slice(0, full + 1)).filter(
        ({ width, height }) => Math.min(width, height) <= lines,
      );
      const best = () => shown.findLast((one) => one.bandwidth <= Math.min(most, limit)) ?? left[0];
      if (best().bandwidth > rate && best() !== left[0] && ahead < ENOUGH) {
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
      if (now === left[0]) return false;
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
