import { CJK_NAME, EMOJI_NAME, HEBREW_NAME, LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { excerptOf, graphemes, initialsOf } from "../text";

describe("graphemes", () => {
  it("keeps an emoji with a skin tone or a joiner whole", () => {
    expect(graphemes(EMOJI_NAME)).toEqual(["🌿", "👩🏽‍🎨"]);
    expect(graphemes("🇩🇪")).toHaveLength(1);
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
    ["two emoji words", "🌿 👩🏽‍🎨", "🌿👩🏽‍🎨"],
    ["an accented letter written with a combining mark", "Émile Rask", "ÉR"],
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
    const text = "👩🏽‍🎨".repeat(10);
    const cut = excerptOf(text, 5);
    expect(graphemes(cut)).toEqual([...Array(5).fill("👩🏽‍🎨"), "…"]);
  });

  it("handles right-to-left text", () => {
    const cut = excerptOf(`${LONG_RTL_NAME} ${LONG_RTL_NAME}`, 30);
    expect(graphemes(cut).length).toBeLessThanOrEqual(31);
    expect(cut.endsWith("…")).toBe(true);
  });
});
