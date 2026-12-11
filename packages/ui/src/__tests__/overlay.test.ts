import { AA_TEXT, composite, contrastRatio, formatHex, parseColor } from "../color";
import { PANORAMA, SCREENSHOT, VERY_DARK, VERY_LIGHT } from "../fixtures";
import { dominantColorOf, overlayFor } from "../overlay";
import { MEDIA_ASPECT_RATIOS, MEDIA_FALLBACK_COLOR, nearestAspect } from "../tokens/media";

/** Every 17th step of each channel: 4,096 colours from black to white. */
const GRID = (() => {
  const steps = Array.from({ length: 16 }, (_, i) => i * 17);
  const hex = (n: number) => n.toString(16).padStart(2, "0").toUpperCase();
  return steps.flatMap((r) =>
    steps.flatMap((g) => steps.map((b) => `#${hex(r)}${hex(g)}${hex(b)}`)),
  );
})();

/** Contrast of the chosen text on the chosen scrim over a photo colour. */
function contrastOn(photo: string, dominantColor: string) {
  const choice = overlayFor({ dominantColor });
  const under = formatHex(composite(parseColor(choice.scrimColor), parseColor(photo)));
  return contrastRatio(choice.textColor, under);
}

describe("overlayFor", () => {
  it.each([
    ["a very light photo", VERY_LIGHT, "dark"],
    ["a white photo", "#FFFFFF", "dark"],
    ["a pale yellow photo", "#F4E7A1", "dark"],
    ["a very dark photo", VERY_DARK, "light"],
    ["a black photo", "#000000", "light"],
    ["a deep blue photo", "#0B1E5B", "light"],
  ] as const)("puts a readable scrim on %s", (_, dominantColor, scrim) => {
    const choice = overlayFor({ dominantColor });
    expect(choice.scrim).toBe(scrim);
    expect(choice.tone).toBe(scrim === "dark" ? "onScrimDark" : "onScrimLight");
  });

  it(`keeps text at ${AA_TEXT}:1 or more over the photo colour, for ${GRID.length} colours`, () => {
    const failures = GRID.filter((color) => contrastOn(color, color) < AA_TEXT);
    expect(failures).toEqual([]);
  });

  // The dominant colour is an average. The pixels under a pill can be white
  // or black whatever it is, so the bound must hold for those too.
  it("keeps text readable in the worst case, over white and black pixels", () => {
    for (const color of GRID) {
      const choice = overlayFor({ dominantColor: color });
      expect({ color, ok: choice.worstContrast >= AA_TEXT }).toEqual({ color, ok: true });
      expect(contrastOn("#FFFFFF", color)).toBeGreaterThanOrEqual(choice.worstContrast - 1e-9);
      expect(contrastOn("#000000", color)).toBeGreaterThanOrEqual(choice.worstContrast - 1e-9);
    }
  });

  it("follows the luminance when the server sends one", () => {
    expect(overlayFor({ dominantColor: VERY_DARK, luminance: 0.95 }).scrim).toBe("dark");
    expect(overlayFor({ dominantColor: VERY_LIGHT, luminance: 0.01 }).scrim).toBe("light");
    for (let l = 0; l <= 1; l += 0.05) {
      expect(
        overlayFor({ dominantColor: "#808080", luminance: l }).worstContrast,
      ).toBeGreaterThanOrEqual(AA_TEXT);
    }
  });

  it("switches once, from light to dark scrim, as the photo gets brighter", () => {
    const scrims = Array.from(
      { length: 101 },
      (_, i) => overlayFor({ dominantColor: "#000000", luminance: i / 100 }).scrim,
    );
    const firstDark = scrims.indexOf("dark");
    expect(firstDark).toBeGreaterThan(0);
    expect(scrims.slice(firstDark).every((s) => s === "dark")).toBe(true);
    expect(scrims.slice(0, firstDark).every((s) => s === "light")).toBe(true);
  });
});

// Strings the server must not send but might. Each one used to parse, or
// throw, somewhere between the parser and the contrast check.
const MALFORMED = [
  "",
  " ",
  "\t\n",
  " #FFFFFF",
  "#FFFFFF ",
  "red",
  "transparent",
  "#12345",
  "#1234567",
  "#FFF",
  "#FFFFFFFF",
  "#00000080",
  "#GGGGGG",
  "FFFFFF",
  "##FFFFF",
  "rgb(0, 0, 0)",
  "rgba(0, 0, 0, 0.5)",
  "rgba(0, 0, 0, 1)",
  "rgba(9999, 0, 0, 1)",
  "rgba(-1, 0, 0, 1)",
  "rgba(256, 256, 256, 1)",
  "rgba(0, 0, 0, 2)",
  "rgba(0, 0, 0, 1.0.0)",
  "hsl(0, 0%, 50%)",
  "#FFFFFF\n#000000",
  "#".repeat(10_000),
  `#${"F".repeat(100_000)}`,
  `rgba(${"9".repeat(400)}, 0, 0, 1)`,
];

describe("dominantColorOf", () => {
  it.each(["#000000", "#ffffff", "#7a4E2d", VERY_DARK])("accepts %j", (color) => {
    expect(dominantColorOf(color)).toBe(color.toUpperCase());
  });

  it.each(MALFORMED)("gives the fallback colour for %j", (bad) => {
    expect(dominantColorOf(bad)).toBe(MEDIA_FALLBACK_COLOR);
  });

  it("gives the fallback colour for values that are not strings", () => {
    for (const bad of [undefined, null, 0, 0xffffff, {}, []]) {
      expect(dominantColorOf(bad)).toBe(MEDIA_FALLBACK_COLOR);
    }
  });

  it("has a fallback that is itself valid", () => {
    expect(dominantColorOf(MEDIA_FALLBACK_COLOR)).toBe(MEDIA_FALLBACK_COLOR);
  });
});

describe("overlayFor with a malformed colour", () => {
  it.each(MALFORMED)("does not throw and stays readable for %j", (bad) => {
    const choice = overlayFor({ dominantColor: bad });
    expect(choice).toEqual(overlayFor({ dominantColor: MEDIA_FALLBACK_COLOR }));
    expect(choice.worstContrast).toBeGreaterThanOrEqual(AA_TEXT);
  });

  it("never throws for random strings", () => {
    // A fixed seed, so a failure can be repeated.
    let seed = 0x5eed;
    const next = () => {
      seed = (seed * 1_103_515_245 + 12_345) % 2 ** 31;
      return seed / 2 ** 31;
    };
    const alphabet = "#0123456789abcdefABCDEFGgrba(), .-%\u00a0 \u{1F3FD}";
    const chars = Array.from(alphabet);
    for (let i = 0; i < 5_000; i += 1) {
      const length = Math.floor(next() * 24);
      const value = Array.from(
        { length },
        () => chars[Math.floor(next() * chars.length)] as string,
      ).join("");
      const choice = overlayFor({ dominantColor: value });
      expect({ value, ok: choice.worstContrast >= AA_TEXT }).toEqual({ value, ok: true });
    }
  });

  it("ignores a luminance that is not a finite number", () => {
    for (const luminance of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(() => overlayFor({ dominantColor: "rgba(9999, 0, 0, 1)", luminance })).not.toThrow();
    }
  });
});

describe("nearestAspect", () => {
  it("lists exactly the four ratios the composer crops to", () => {
    expect(MEDIA_ASPECT_RATIOS).toEqual({
      portrait: 4 / 5,
      square: 1,
      landscape: 16 / 9,
      story: 9 / 16,
    });
  });

  it.each([
    ["a panorama", PANORAMA, "landscape"],
    ["a tall screenshot", SCREENSHOT, "story"],
    ["4:5", 4 / 5, "portrait"],
    ["3:4", 3 / 4, "portrait"],
    ["square", 1, "square"],
    ["3:2", 3 / 2, "landscape"],
    ["zero", 0, "square"],
    ["infinity", Number.POSITIVE_INFINITY, "square"],
    ["NaN", Number.NaN, "square"],
    ["a negative number", -2, "square"],
  ] as const)("clamps %s to %s", (_, ratio, aspect) => {
    expect(nearestAspect(ratio)).toBe(aspect);
  });

  it("returns an allowed ratio for any input", () => {
    for (let r = 0.05; r < 20; r *= 1.1) {
      expect(Object.keys(MEDIA_ASPECT_RATIOS)).toContain(nearestAspect(r));
    }
  });
});
