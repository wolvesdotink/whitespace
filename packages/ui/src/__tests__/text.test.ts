import { CJK_NAME, EMOJI_NAME, HEBREW_NAME, LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { TEXT_POST_LAYOUT } from "../tokens/media";

type TextModule = typeof import("../text");
type TextCardModule = typeof import("../components/TextCard");

/**
 * Loads the text helpers and `TextCard` afresh, with or without
 * `Intl.Segmenter`. Hermes may ship without one. The helpers must not
 * depend on it, so they must give the same result either way.
 */
function load(withSegmenter: boolean): TextModule & TextCardModule {
  const intl = Intl as { Segmenter?: unknown };
  const saved = intl.Segmenter;
  if (!withSegmenter) delete intl.Segmenter;
  try {
    let loaded: (TextModule & TextCardModule) | undefined;
    jest.isolateModules(() => {
      loaded = {
        ...(jest.requireActual("../text") as TextModule),
        ...(jest.requireActual("../components/TextCard") as TextCardModule),
      };
    });
    if (loaded === undefined) throw new Error("The modules did not load.");
    return loaded;
  } finally {
    intl.Segmenter = saved;
  }
}

const ARTIST = "👩🏽‍🎨";

it("runs in an engine that has Intl.Segmenter, so both cases below differ", () => {
  expect((Intl as { Segmenter?: unknown }).Segmenter).toBeDefined();
});

describe.each([
  ["with Intl.Segmenter", true],
  ["without Intl.Segmenter", false],
])("%s", (_, withSegmenter) => {
  const { excerptOf, graphemes, initialsOf, textPostLayout } = load(withSegmenter);

  describe("graphemes", () => {
    it.each([
      ["an emoji with a skin tone and a joiner", EMOJI_NAME, ["🌿", ARTIST]],
      ["a repeated joined emoji", ARTIST.repeat(3), [ARTIST, ARTIST, ARTIST]],
      ["a family joined by joiners", "👨‍👩‍👧‍👦x", ["👨‍👩‍👧‍👦", "x"]],
      ["an emoji modifier", "👋🏽👋", ["👋🏽", "👋"]],
      ["a variation selector", "❤️a", ["❤️", "a"]],
      ["a keycap", "1️⃣2", ["1️⃣", "2"]],
      ["a flag", "🇩🇪", ["🇩🇪"]],
      ["two flags in a row", "🇩🇪🇫🇷", ["🇩🇪", "🇫🇷"]],
      ["three regional indicators", "🇩🇪🇫", ["🇩🇪", "🇫"]],
      ["a subdivision flag with tags", "🏴󠁧󠁢󠁳󠁣󠁴󠁿.", ["🏴󠁧󠁢󠁳󠁣󠁴󠁿", "."]],
      ["a letter with a combining accent", "éa", ["é", "a"]],
      ["a letter with two combining marks", "ä́", ["ä́"]],
      ["Hebrew with points", "שָׁלוֹם", ["שָׁ", "ל", "וֹ", "ם"]],
      ["Arabic with vowel marks", "مَرْحَبًا", ["مَ", "رْ", "حَ", "بً", "ا"]],
      ["Hangul syllables", "한국", ["한", "국"]],
      ["Hangul jamo that form one syllable", "각ᄀ", ["각", "ᄀ"]],
      ["a Hangul syllable with a trailing jamo", "각", ["각"]],
      ["CR LF", "a\r\nb", ["a", "\r\n", "b"]],
      ["LF CR", "\n\r", ["\n", "\r"]],
      ["a mark after a line break", "\ń", ["\n", "́"]],
      ["a joiner between letters", "a‍b", ["a‍", "b"]],
      ["Thai with a vowel that attaches", "กำ", ["กำ"]],
      ["a script without spaces", CJK_NAME, ["山", "田", "花", "子"]],
      ["a Devanagari conjunct of ka, virama and ssa", "\u0915\u094D\u0937", ["\u0915\u094D\u0937"]],
      [
        "an emoji, a spacing mark, a joiner and an emoji",
        "\u{1F469}\u0903\u200D\u{1F469}",
        ["\u{1F469}\u0903\u200D", "\u{1F469}"],
      ],
      ["an empty string", "", []],
    ])("splits %s", (_, text, expected) => {
      expect(graphemes(text)).toEqual(expected);
    });
  });

  describe("initialsOf", () => {
    it.each([
      ["two words", "Mira Tolvane", "MT"],
      ["one word", "Quorra", "Q"],
      ["the first and last of many words", LONG_NAME, "AH"],
      ["lower case", "elin vask", "EV"],
      ["Arabic", LONG_RTL_NAME, "عن"],
      ["Hebrew", HEBREW_NAME, "נב"],
      ["a script without spaces", CJK_NAME, "山"],
      ["an emoji-only name", EMOJI_NAME, "🌿"],
      ["two emoji words", `🌿 ${ARTIST}`, `🌿${ARTIST}`],
      ["a decomposed accented letter", "Émile Rask", "ÉR"],
      ["a decomposed accent in lower case", "émile öst", "ÉÖ"],
      ["a flag", "🇩🇪 Tolvane", "🇩🇪T"],
      ["an empty name", "", ""],
      ["only spaces", "   ", ""],
    ])("takes %s", (_, name, expected) => {
      expect(initialsOf(name)).toBe(expected);
    });
  });

  describe("excerptOf", () => {
    it("returns short text unchanged", () => {
      expect(excerptOf("Short text.", 20)).toBe("Short text.");
    });

    it("cuts at a word boundary and adds an ellipsis", () => {
      expect(excerptOf("one two three four five six", 15)).toBe("one two three…");
    });

    it("never splits a grapheme", () => {
      const cut = excerptOf(ARTIST.repeat(10), 5);
      expect(cut).toBe(`${ARTIST.repeat(5)}…`);
      expect(graphemes(cut)).toEqual([...Array(5).fill(ARTIST), "…"]);
    });

    it("never splits a flag or a combining accent", () => {
      expect(excerptOf("🇩🇪".repeat(4), 3)).toBe(`${"🇩🇪".repeat(3)}…`);
      expect(excerptOf("é".repeat(4), 3)).toBe(`${"é".repeat(3)}…`);
    });

    it("handles right-to-left text", () => {
      const cut = excerptOf(`${LONG_RTL_NAME} ${LONG_RTL_NAME}`, 30);
      expect(graphemes(cut).length).toBeLessThanOrEqual(31);
      expect(cut.endsWith("…")).toBe(true);
    });
  });

  describe("textPostLayout", () => {
    it("counts a joined emoji as one character", () => {
      const max = TEXT_POST_LAYOUT.displayMax;
      // 31 of these are 124 code points but 31 graphemes.
      expect(textPostLayout(ARTIST.repeat(31))).toBe("display");
      expect(textPostLayout(ARTIST.repeat(max))).toBe("display");
      expect(textPostLayout(ARTIST.repeat(max + 1))).toBe("body");
    });
  });
});

// Node's Intl.Segmenter serves as the reference here. Node 24 ships ICU with
// Unicode 17, the version unicode-segmenter implements.
describe("graphemes against Intl.Segmenter", () => {
  const { graphemes } = load(false);
  const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });
  const reference = (text: string) => Array.from(segmenter.segment(text), (part) => part.segment);
  const text = (codePoints: readonly number[]) => String.fromCodePoint(...codePoints);

  // Cases in the spirit of the Unicode GraphemeBreakTest data, as code
  // points, grouped by the rules they exercise.
  const CASES: Record<string, readonly (readonly number[])[]> = {
    "CR, LF and controls (GB3 to GB5)": [
      [0x0d, 0x0a],
      [0x0a, 0x0d],
      [0x0d, 0x0308],
      [0x0d, 0x0a, 0x0308],
      [0x0001, 0x0308],
      [0x0308, 0x0001],
      [0x0061, 0x0000, 0x0062],
      [0x0061, 0x2028, 0x0062],
      [0x0061, 0x200b, 0x0062],
      [0x00ad, 0x0061],
    ],
    "Hangul syllables and jamo (GB6 to GB8)": [
      [0x1100, 0x1100],
      [0x1100, 0x1161],
      [0x1100, 0xac00],
      [0x1100, 0xac01],
      [0x1161, 0x1161],
      [0x1161, 0x11a8],
      [0xac00, 0x1161],
      [0xac00, 0x11a8],
      [0xac01, 0x11a8],
      [0xac01, 0x1161],
      [0x11a8, 0x11a8],
      [0x11a8, 0x1100],
      [0xac00, 0x1100],
      [0x1100, 0x1161, 0x11a8, 0x0308],
      [0xa960, 0xd7b0, 0xd7cb],
    ],
    "Extend, ZWJ and SpacingMark (GB9, GB9a)": [
      [0x0061, 0x0308],
      [0x0061, 0x200d],
      [0x0061, 0x0903],
      [0x0903, 0x0061],
      [0x0020, 0x0308, 0x0903],
      [0x0e01, 0x0e33],
      [0x0e33, 0x0e01],
      [0x0061, 0x200c, 0x0062],
      [0x0308],
      [0x200d],
    ],
    "Prepend (GB9b)": [
      [0x0600, 0x0020],
      [0x0600, 0x0061],
      [0x0600, 0x000a],
      [0x0600, 0x0001],
      [0x0600, 0x0308],
      [0x110bd, 0x0661],
      [0x0d4e, 0x0d15],
      [0x0061, 0x0600],
      [0x0600, 0x0600, 0x0061],
    ],
    "Indic conjuncts (GB9c)": [
      [0x0915, 0x094d, 0x0924],
      [0x0915, 0x094d, 0x0937],
      [0x0915, 0x094d, 0x094d, 0x0924],
      [0x0915, 0x093c, 0x094d, 0x0924],
      [0x0915, 0x094d, 0x093c, 0x0924],
      [0x0915, 0x094d, 0x200d, 0x0924],
      [0x0915, 0x200d, 0x094d, 0x0924],
      [0x0915, 0x094d, 0x0061],
      [0x0915, 0x0924],
      [0x0061, 0x094d, 0x0924],
      [0x0995, 0x09cd, 0x09b7],
      [0x0a95, 0x0acd, 0x0ab7],
      [0x0d15, 0x0d4d, 0x0d37],
      [0x0915, 0x094d, 0x0924, 0x094d, 0x092f],
    ],
    "emoji sequences (GB11)": [
      [0x1f476, 0x1f3ff, 0x1f476],
      [0x1f6d1, 0x200d, 0x1f6d1],
      [0x0061, 0x200d, 0x1f6d1],
      [0x2701, 0x200d, 0x2701],
      [0x0061, 0x200d, 0x2701],
      [0x1f469, 0x0308, 0x200d, 0x1f469],
      [0x1f469, 0x0903, 0x200d, 0x1f469],
      [0x1f469, 0x200d, 0x200d, 0x1f469],
      [0x1f469, 0x200d, 0x0061],
      [0x1f469, 0x1f3fd, 0x200d, 0x1f3a8],
      [0x1f468, 0x200d, 0x1f469, 0x200d, 0x1f467, 0x200d, 0x1f466],
      [0x2764, 0xfe0f, 0x200d, 0x1f525],
      [0x0031, 0xfe0f, 0x20e3],
      [0x1f3f4, 0xe0067, 0xe0062, 0xe0073, 0xe0063, 0xe0074, 0xe007f],
      [0x1f3f3, 0xfe0f, 0x200d, 0x26a7, 0xfe0f],
    ],
    "regional indicators (GB12, GB13)": [
      [0x1f1e9, 0x1f1ea],
      [0x1f1e9, 0x1f1ea, 0x1f1eb],
      [0x1f1e9, 0x1f1ea, 0x1f1eb, 0x1f1f7],
      [0x0061, 0x1f1e9, 0x1f1ea, 0x1f1eb, 0x0062],
      [0x1f1e9, 0x0308, 0x1f1ea],
      [0x1f1e9, 0x200d, 0x1f1ea],
      [0x1f1e9, 0x1f1ea, 0x200d, 0x1f1eb],
    ],
    "surrogates and unassigned code points": [
      [0xd800, 0x0308],
      [0x0061, 0xdc00],
      [0x0378, 0x0308],
      [0x10ffff, 0x0308],
    ],
  };

  describe.each(Object.entries(CASES))("%s", (_, cases) => {
    it.each(
      cases.map((codePoints) => [codePoints.map((c) => c.toString(16)).join(" "), codePoints]),
    )("splits %s as Intl.Segmenter does", (_, codePoints) => {
      expect(graphemes(text(codePoints))).toEqual(reference(text(codePoints)));
    });
  });

  it("splits random strings of tricky code points as Intl.Segmenter does", () => {
    // One of each class the rules name, plus code points that sit at the
    // edges of those classes.
    const POOL = [
      0x0d, 0x0a, 0x0001, 0x0020, 0x0061, 0x0308, 0x200c, 0x200d, 0x0903, 0x0600, 0x110bd, 0x1100,
      0x1161, 0x11a8, 0xac00, 0xac01, 0x1f1e9, 0x1f1ea, 0x1f1eb, 0x1f469, 0x1f3fd, 0x2764, 0xfe0f,
      0x1f6d1, 0x2701, 0x00a9, 0x0915, 0x0924, 0x094d, 0x093c, 0x0995, 0x09cd, 0x0e01, 0x0e33,
      0xe0067, 0xe007f, 0x20e3, 0x05d0, 0x05b8, 0x0627, 0x064e, 0x4e00, 0xd800, 0xdc00, 0x00ad,
      0x2028, 0xfeff,
    ];
    // A fixed seed, so a failure can be reproduced.
    let seed = 0x5eed;
    const random = () => {
      seed = (seed + 0x6d2b79f5) | 0;
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
    const mismatches: { codePoints: string; ours: string[]; reference: string[] }[] = [];
    for (let i = 0; i < 5000; i++) {
      const length = 1 + Math.floor(random() * 8);
      const codePoints = Array.from(
        { length },
        () => POOL[Math.floor(random() * POOL.length)] as number,
      );
      const ours = graphemes(text(codePoints));
      const expected = reference(text(codePoints));
      if (JSON.stringify(ours) !== JSON.stringify(expected)) {
        mismatches.push({
          codePoints: codePoints.map((c) => c.toString(16)).join(" "),
          ours,
          reference: expected,
        });
      }
    }
    expect(mismatches).toEqual([]);
  });

  it("agrees on the fixtures and mixed text", () => {
    const samples = [
      LONG_NAME,
      LONG_RTL_NAME,
      HEBREW_NAME,
      EMOJI_NAME,
      CJK_NAME,
      `Amália ${ARTIST} 🇩🇪🇫🇷 한국어 ❤️ 👋🏿 \r\n tab\tend`,
      "𝒜𝓁𝓅𝒽𝒶 surrogate letters",
      "क्षत्रिय हिन्दी",
    ];
    for (const sample of samples) {
      expect({ sample, parts: graphemes(sample) }).toEqual({ sample, parts: reference(sample) });
    }
  });
});
