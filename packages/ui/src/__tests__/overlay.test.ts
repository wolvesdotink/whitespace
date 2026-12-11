import { AA_TEXT, composite, contrastRatio, formatHex, parseColor } from "../color";
import { PANORAMA, SCREENSHOT, VERY_DARK, VERY_LIGHT } from "../fixtures";
import { dominantColorOf, overlayFor } from "../overlay";
import { palettes } from "../tokens/colors";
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

// The tests above call the production colour maths to check the production
// result, so a bug in that maths would pass them. These do not: the
// expected values come from arithmetic done by hand and from a separate
// implementation of the WCAG 2 formulas written here.
describe("overlayFor against reference values", () => {
  const { scrimDark, onScrimDark, scrimLight, onScrimLight } = palettes.light;

  it("ships the scrims the hand-computed values assume", () => {
    expect({ scrimDark, onScrimDark, scrimLight, onScrimLight }).toEqual({
      scrimDark: "rgba(14, 14, 13, 0.62)",
      onScrimDark: "#F7F5F0",
      scrimLight: "rgba(247, 245, 240, 0.8)",
      onScrimLight: "#171614",
    });
  });

  // Dark scrim over a white photo, text #F7F5F0.
  //   Scrim on white: 14 * 0.62 + 255 * 0.38 = 105.58, and 13 * 0.62 + 96.9
  //   = 104.96. Rounded to 8 bits: (106, 106, 105).
  //   Linear: ((106 / 255 + 0.055) / 1.055) ^ 2.4 = 0.14413,
  //   ((105 / 255 + 0.055) / 1.055) ^ 2.4 = 0.14126.
  //   L = 0.2126 * 0.14413 + 0.7152 * 0.14413 + 0.0722 * 0.14126 = 0.14392.
  //   Text: 247, 245, 240 give 0.93011, 0.91310, 0.87137, so
  //   L = 0.19774 + 0.65305 + 0.06291 = 0.91370.
  //   Ratio: (0.91370 + 0.05) / (0.14392 + 0.05) = 0.96370 / 0.19392 = 4.9695.
  it("matches the hand-computed contrast of the dark scrim over white", () => {
    const choice = overlayFor({ dominantColor: "#FFFFFF" });
    expect(choice.scrim).toBe("dark");
    // Over white is the worst case for the dark scrim.
    expect(choice.worstContrast).toBeCloseTo(4.9695, 3);
  });

  // Light scrim over a black photo, text #171614.
  //   Scrim on black: 247 * 0.8 = 197.6, 245 * 0.8 = 196, 240 * 0.8 = 192.
  //   Rounded to 8 bits: (198, 196, 192).
  //   Linear: 0.56471, 0.55201, 0.52712.
  //   L = 0.2126 * 0.56471 + 0.7152 * 0.55201 + 0.0722 * 0.52712 = 0.55291.
  //   Text: 23, 22, 20 give 0.00857, 0.00802, 0.00700, so
  //   L = 0.00182 + 0.00574 + 0.00051 = 0.00806.
  //   Ratio: (0.55291 + 0.05) / (0.00806 + 0.05) = 0.60291 / 0.05806 = 10.384.
  it("matches the hand-computed contrast of the light scrim over black", () => {
    const choice = overlayFor({ dominantColor: "#000000" });
    expect(choice.scrim).toBe("light");
    expect(choice.worstContrast).toBeCloseTo(10.3835, 2);
  });

  // A second implementation of the formulas, kept apart from src/color.ts.
  type Channels = readonly [number, number, number];
  const refHex = (hex: string): Channels => {
    const n = Number.parseInt(hex.slice(1), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  };
  const refRgba = (value: string): { rgb: Channels; alpha: number } => {
    const parts = value.slice(5, -1).split(",").map(Number);
    return { rgb: [parts[0] ?? 0, parts[1] ?? 0, parts[2] ?? 0], alpha: parts[3] ?? 1 };
  };
  const refLinear = (channel: number) => {
    const s = channel / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  const refLuminance = ([r, g, b]: Channels) =>
    0.2126 * refLinear(r) + 0.7152 * refLinear(g) + 0.0722 * refLinear(b);
  // Lays the scrim over the photo and rounds to 8 bits, as a screen stores it.
  const refOver = (scrim: string, photo: Channels): Channels => {
    const { rgb, alpha } = refRgba(scrim);
    const mix = (i: 0 | 1 | 2) => Math.round(rgb[i] * alpha + photo[i] * (1 - alpha));
    return [mix(0), mix(1), mix(2)];
  };
  const refRatio = (a: Channels, b: Channels) => {
    const [hi, lo] = [refLuminance(a), refLuminance(b)].sort((x, y) => y - x) as [number, number];
    return (hi + 0.05) / (lo + 0.05);
  };

  it("checks the reference implementation against the hand-computed values", () => {
    expect(refRatio(refHex(onScrimDark), refOver(scrimDark, [255, 255, 255]))).toBeCloseTo(
      4.9695,
      3,
    );
    expect(refRatio(refHex(onScrimLight), refOver(scrimLight, [0, 0, 0]))).toBeCloseTo(10.3835, 2);
  });

  it(`reports the worst contrast the reference computes, for ${GRID.length} colours`, () => {
    const mismatches: string[] = [];
    for (const color of GRID) {
      const choice = overlayFor({ dominantColor: color });
      const text = refHex(choice.textColor);
      const expected = Math.min(
        ...[refHex(color), [255, 255, 255] as const, [0, 0, 0] as const].map((photo) =>
          refRatio(text, refOver(choice.scrimColor, photo)),
        ),
      );
      if (Math.abs(choice.worstContrast - expected) > 1e-9 || expected < AA_TEXT) {
        mismatches.push(`${color}: ${choice.worstContrast} vs ${expected}`);
      }
    }
    expect(mismatches).toEqual([]);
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
