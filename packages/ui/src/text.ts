/**
 * Text helpers that count what a reader sees as one character. An emoji
 * with a skin tone, a flag or a letter with combining marks is one grapheme
 * but several code points, so slicing a string by index can split it.
 */

import { collectGraphemes } from "unicode-segmenter/grapheme";

/**
 * Splits text into graphemes by the extended grapheme cluster rules of
 * Unicode UAX #29. It uses `unicode-segmenter` on every engine, so iOS,
 * Android and the web split text the same way, whether or not the engine
 * has `Intl.Segmenter`. Hermes may ship without one.
 */
export function graphemes(text: string): string[] {
  return collectGraphemes(text);
}

/**
 * Up to two initials for an avatar without a photo: the first grapheme of
 * the first and of the last word. A name of one word, or in a script without
 * spaces, gives one. Returns an empty string when the name has no visible
 * characters.
 */
export function initialsOf(name: string): string {
  const words = name
    .trim()
    .split(/\s+/u)
    .filter((word) => word !== "");
  const first = words[0];
  if (first === undefined) return "";
  const last = words.length > 1 ? words[words.length - 1] : undefined;
  const pick = (word: string) => graphemes(word)[0] ?? "";
  const letters = pick(first) + (last === undefined ? "" : pick(last));
  return letters.toLocaleUpperCase();
}

/**
 * Shortens text to at most `max` graphemes. It cuts at the last space before
 * the limit when there is one in the second half, so words stay whole, and
 * ends with an ellipsis. Text that fits comes back unchanged.
 */
export function excerptOf(text: string, max: number): string {
  const parts = graphemes(text.trim());
  if (parts.length <= max) return text.trim();
  const cut = parts.slice(0, max);
  const space = cut.lastIndexOf(" ");
  const kept = space > max / 2 ? cut.slice(0, space) : cut;
  return `${kept.join("").trimEnd()}…`;
}
