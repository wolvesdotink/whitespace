import { AA_TEXT, composite, contrastRatio, formatHex, parseColor } from "../color";
import { type ColorName, palettes } from "../tokens/colors";
import { iconSize, layout, radius, strokeWidth, touch } from "../tokens/scale";
import { typeScale } from "../tokens/typography";

const schemes = Object.keys(palettes) as (keyof typeof palettes)[];

describe("contrast", () => {
  it("computes WCAG ratios", () => {
    expect(contrastRatio("#FFFFFF", "#000000")).toBeCloseTo(21, 5);
    expect(contrastRatio("#000000", "#000000")).toBeCloseTo(1, 5);
    expect(contrastRatio("#777777", "#FFFFFF")).toBeCloseTo(4.48, 2);
    // Half-transparent black over white is mid grey.
    expect(contrastRatio("rgba(0, 0, 0, 0.5)", "#FFFFFF")).toBeCloseTo(
      contrastRatio("#808080", "#FFFFFF"),
      1,
    );
  });

  const pairs: [ColorName, ColorName][] = [
    ["text", "frame"],
    ["text", "panel"],
    ["textMuted", "frame"],
    ["textMuted", "panel"],
  ];

  it.each(schemes.flatMap((scheme) => pairs.map(([fg, bg]) => [scheme, fg, bg] as const)))(
    "%s: %s on %s meets AA",
    (scheme, fg, bg) => {
      const colors = palettes[scheme];
      expect(contrastRatio(colors[fg], colors[bg])).toBeGreaterThanOrEqual(AA_TEXT);
    },
  );

  // A scrim sits on a photo of any colour. Text on it must stay readable on the
  // worst photo: white under a dark scrim, black under a light one. Checking
  // both extremes for both scrims covers every grey in between.
  it.each(schemes)("%s: text on a scrim meets AA over a white or a black photo", (scheme) => {
    const c = palettes[scheme];
    for (const photo of ["#FFFFFF", "#000000"]) {
      const darkLayer = contrastOnScrim(c.onScrimDark, c.scrimDark, photo);
      const lightLayer = contrastOnScrim(c.onScrimLight, c.scrimLight, photo);
      expect({ photo, darkLayer: darkLayer >= AA_TEXT }).toEqual({ photo, darkLayer: true });
      expect({ photo, lightLayer: lightLayer >= AA_TEXT }).toEqual({ photo, lightLayer: true });
    }
  });
});

/** Contrast of text on a translucent scrim that lies on a photo. */
function contrastOnScrim(text: string, scrim: string, photo: string): number {
  return contrastRatio(text, formatHex(composite(parseColor(scrim), parseColor(photo))));
}

describe("themes", () => {
  it("define the same keys", () => {
    const [first, ...rest] = schemes.map((scheme) => Object.keys(palettes[scheme]).sort());
    for (const keys of rest) expect(keys).toEqual(first);
  });

  it("use only colour formats the contrast check reads", () => {
    for (const scheme of schemes) {
      for (const value of Object.values(palettes[scheme])) {
        expect(value).toMatch(/^(#[0-9A-F]{6}|rgba\(\d+, \d+, \d+, [\d.]+\))$/);
      }
    }
  });

  it("have no accent: every opaque colour is a near grey", () => {
    for (const scheme of schemes) {
      for (const value of Object.values(palettes[scheme])) {
        const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(value.slice(i, i + 2), 16));
        if (!value.startsWith("#")) continue;
        expect(Math.max(r ?? 0, g ?? 0, b ?? 0) - Math.min(r ?? 0, g ?? 0, b ?? 0)).toBeLessThan(
          16,
        );
      }
    }
  });
});

describe("scale", () => {
  it("keeps touch targets at 44 pt or more", () => {
    expect(touch.min).toBeGreaterThanOrEqual(44);
  });

  it("designs for a 360 pt wide screen", () => {
    expect(layout.baseWidth).toBe(360);
    expect(layout.baseWidth - 2 * layout.gutter).toBeGreaterThanOrEqual(280);
  });

  it("keeps panel radii between 28 and 36 pt", () => {
    for (const r of [radius.card, radius.panel, radius.sheet]) {
      expect(r).toBeGreaterThanOrEqual(28);
      expect(r).toBeLessThanOrEqual(36);
    }
  });

  it("gives every text style a line height above its size", () => {
    for (const style of Object.values(typeScale)) {
      expect(style.lineHeight).toBeGreaterThan(style.fontSize);
    }
  });

  it("orders the type scale from display down to caption", () => {
    const sizes = ["display", "title", "body", "label", "caption"].map(
      (v) => typeScale[v as keyof typeof typeScale].fontSize,
    );
    expect([...sizes].sort((a, b) => b - a)).toEqual(sizes);
  });

  it("draws icons on the 24 pt grid with 2 pt strokes", () => {
    expect(iconSize.medium).toBe(24);
    expect(strokeWidth).toBe(2);
  });
});
