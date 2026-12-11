import { CJK_NAME, EMOJI_NAME, HEBREW_NAME, LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { TEXT_POST_LAYOUT } from "../tokens/media";

type TextModule = typeof import("../text");
type TextCardModule = typeof import("../components/TextCard");

/**
 * Loads the text helpers and `TextCard` afresh, with or without
 * `Intl.Segmenter`. The module picks its splitter when it loads, so the
 * segmenter must be gone before then. Hermes may ship without one.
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

it("runs in an engine that has Intl.Segmenter, so both paths below are tested", () => {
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

describe("the fallback splitter", () => {
  it("agrees with Intl.Segmenter on the fixtures and mixed text", () => {
    const { fallbackGraphemes, graphemes } = load(true);
    const samples = [
      LONG_NAME,
      LONG_RTL_NAME,
      HEBREW_NAME,
      EMOJI_NAME,
      CJK_NAME,
      `Amália ${ARTIST} 🇩🇪🇫🇷 한국어 ❤️ 👋🏿 \r\n tab\tend`,
      "𝒜𝓁𝓅𝒽𝒶 surrogate letters",
    ];
    for (const text of samples) {
      expect({ text, parts: fallbackGraphemes(text) }).toEqual({ text, parts: graphemes(text) });
    }
  });
});
