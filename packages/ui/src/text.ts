/**
 * Text helpers that count what a reader sees as one character. An emoji
 * with a skin tone, a flag or a letter with combining marks is one grapheme
 * but several code points, so slicing a string by index can split it.
 */

type Segmenter = { segment(text: string): Iterable<{ segment: string }> };
type SegmenterConstructor = new (
  locale?: string,
  options?: { granularity: "grapheme" },
) => Segmenter;

const SegmenterImpl = (Intl as unknown as { Segmenter?: SegmenterConstructor }).Segmenter;
const segmenter =
  SegmenterImpl === undefined ? null : new SegmenterImpl(undefined, { granularity: "grapheme" });

/**
 * Splits text into graphemes. It uses `Intl.Segmenter` where the engine has
 * one, and otherwise `fallbackGraphemes`, which gives the same result for the
 * text a feed shows.
 */
export function graphemes(text: string): string[] {
  if (segmenter === null) return fallbackGraphemes(text);
  return Array.from(segmenter.segment(text), (part) => part.segment);
}

// The grapheme cluster rules of Unicode UAX #29, cut down to what names and
// posts need: combining marks, variation selectors, emoji with modifiers and
// joiners, flags, tag sequences, Hangul jamo and CR LF. It leaves out the
// Prepend class and Indic conjuncts (rule GB9c), so a Devanagari conjunct
// may split where `Intl.Segmenter` keeps it whole. Hermes supports the
// Unicode property escapes used here.
type Kind =
  | "cr"
  | "lf"
  | "control"
  | "extend"
  | "zwj"
  | "regional"
  | "pictographic"
  | "l"
  | "v"
  | "t"
  | "lv"
  | "lvt"
  | "other";

// Marks, emoji modifiers, the zero-width non-joiner, the tag characters of
// subdivision flags, and the two Thai and Lao vowels that attach like marks.
const EXTEND = /^[\p{M}\p{Emoji_Modifier}\u200C\u0E33\u0EB3\u{E0020}-\u{E007F}]$/u;
const CONTROL = /^[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]$/u;
const PICTOGRAPHIC = /^\p{Extended_Pictographic}$/u;
const REGIONAL = /^\p{Regional_Indicator}$/u;

function kindOf(char: string): Kind {
  const cp = char.codePointAt(0) ?? 0;
  if (cp === 0x0d) return "cr";
  if (cp === 0x0a) return "lf";
  if (cp === 0x200d) return "zwj";
  // Before CONTROL, because the non-joiner and the tags are format characters.
  if (EXTEND.test(char)) return "extend";
  if (CONTROL.test(char)) return "control";
  if (REGIONAL.test(char)) return "regional";
  if ((cp >= 0x1100 && cp <= 0x115f) || (cp >= 0xa960 && cp <= 0xa97c)) return "l";
  if ((cp >= 0x1160 && cp <= 0x11a7) || (cp >= 0xd7b0 && cp <= 0xd7c6)) return "v";
  if ((cp >= 0x11a8 && cp <= 0x11ff) || (cp >= 0xd7cb && cp <= 0xd7fb)) return "t";
  if (cp >= 0xac00 && cp <= 0xd7a3) return (cp - 0xac00) % 28 === 0 ? "lv" : "lvt";
  if (PICTOGRAPHIC.test(char)) return "pictographic";
  return "other";
}

/**
 * Splits text into graphemes without `Intl.Segmenter`. Exported for tests,
 * which also run `graphemes` with the segmenter removed.
 */
export function fallbackGraphemes(text: string): string[] {
  const clusters: string[] = [];
  let current = "";
  let previous: Kind | null = null;
  // True after a pictographic character followed only by marks, so a joiner
  // after it may join the next pictograph (rule GB11).
  let emoji = false;
  let emojiBeforeJoiner = false;
  // How many regional indicators in a row, so flags pair up (GB12, GB13).
  let regionals = 0;
  for (const char of text) {
    const kind = kindOf(char);
    if (previous !== null && !joins(previous, kind, emojiBeforeJoiner, regionals)) {
      clusters.push(current);
      current = "";
    }
    current += char;
    emojiBeforeJoiner = kind === "zwj" && emoji;
    emoji = kind === "pictographic" || (emoji && kind === "extend");
    regionals = kind === "regional" ? regionals + 1 : 0;
    previous = kind;
  }
  if (current !== "") clusters.push(current);
  return clusters;
}

/** Whether `next` belongs to the same grapheme as the character before it. */
function joins(previous: Kind, next: Kind, emojiBeforeJoiner: boolean, regionals: number) {
  if (previous === "cr" && next === "lf") return true;
  const breaks = ["cr", "lf", "control"];
  if (breaks.includes(previous) || breaks.includes(next)) return false;
  if (previous === "l" && ["l", "v", "lv", "lvt"].includes(next)) return true;
  if ((previous === "lv" || previous === "v") && (next === "v" || next === "t")) return true;
  if ((previous === "lvt" || previous === "t") && next === "t") return true;
  if (next === "extend" || next === "zwj") return true;
  if (previous === "zwj" && next === "pictographic") return emojiBeforeJoiner;
  if (previous === "regional" && next === "regional") return regionals % 2 === 1;
  return false;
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
