import { AA_TEXT, composite, contrastRatio, formatHex, parseColor } from "../color";
import { PANORAMA, SCREENSHOT, VERY_DARK, VERY_LIGHT } from "../fixtures";
import { overlayFor } from "../overlay";
import { MEDIA_ASPECT_RATIOS, nearestAspect } from "../tokens/media";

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

  it.each(["", "red", "#12345", "rgba(0, 0, 0, 0.5)"])(
    "stays readable for a bad colour %j",
    (bad) => {
      expect(overlayFor({ dominantColor: bad }).worstContrast).toBeGreaterThanOrEqual(AA_TEXT);
    },
  );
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
