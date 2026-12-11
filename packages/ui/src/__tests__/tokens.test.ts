import { AA_TEXT, composite, contrastRatio, formatHex, luminance, parseColor } from "../color";
import { palettes, SURFACES, type Surface } from "../tokens/colors";

const HAIRLINE_MIN = 1.25;
const PRESSED_MIN = 1.15;

import { iconSize, layout, radius, space, strokeWidth, touch } from "../tokens/scale";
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

  const surfaces = Object.keys(SURFACES) as Surface[];
  const cases = schemes.flatMap((scheme) => surfaces.map((surface) => [scheme, surface] as const));

  it.each(cases)("%s: text and muted text on the %s meet AA", (scheme, surface) => {
    const colors = palettes[scheme];
    const roles = SURFACES[surface];
    const background = colors[roles.background];
    expect(contrastRatio(colors[roles.foreground], background)).toBeGreaterThanOrEqual(AA_TEXT);
    expect(contrastRatio(colors[roles.muted], background)).toBeGreaterThanOrEqual(AA_TEXT);
  });

  // Hairlines and the pressed layer carry no text, so AA does not apply. They
  // must still show: a hairline at 1.25:1 or more against its surface, and the
  // pressed layer at 1.15:1 or more, so a press visibly changes the control.
  it.each(cases)("%s: the hairline and the pressed layer show on the %s", (scheme, surface) => {
    const colors = palettes[scheme];
    const roles = SURFACES[surface];
    const background = colors[roles.background];
    expect(contrastRatio(colors[roles.hairline], background)).toBeGreaterThanOrEqual(HAIRLINE_MIN);
    expect(contrastRatio(colors[roles.pressed], background)).toBeGreaterThanOrEqual(PRESSED_MIN);
  });

  it("gives every surface its own tokens", () => {
    const tokens = surfaces.flatMap((surface) => Object.values(SURFACES[surface]));
    expect(new Set(tokens).size).toBe(tokens.length);
  });

  // The signature look: a near-black frame in both themes, warm off-white
  // panels in light and dark panels in dark.
  it.each(schemes)("%s: frames the panels in near black", (scheme) => {
    const colors = palettes[scheme];
    expect(luminance(parseColor(colors.frame))).toBeLessThan(0.01);
  });

  it("uses off-white panels in light and dark panels in dark", () => {
    expect(luminance(parseColor(palettes.light.panel))).toBeGreaterThan(0.85);
    expect(luminance(parseColor(palettes.dark.panel))).toBeLessThan(0.02);
  });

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

  // Liquid Glass blurs and lightens what lies under it, but how much depends
  // on the system. The tint alone must keep the panel's text readable over a
  // white or a black photo, so the check ignores the glass itself. Glass
  // holds controls in the foreground colour, never muted text.
  it.each(schemes)("%s: panel text on the glass tint meets AA over any photo", (scheme) => {
    const c = palettes[scheme];
    for (const photo of ["#FFFFFF", "#000000"]) {
      const ratio = contrastOnScrim(c.onPanel, c.glassTint, photo);
      expect({ photo, ratio: ratio >= AA_TEXT }).toEqual({ photo, ratio: true });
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
    for (const r of [radius.card, radius.panel]) {
      expect(r).toBeGreaterThanOrEqual(28);
      expect(r).toBeLessThanOrEqual(36);
    }
  });

  it("insets a photo in a panel with a radius that runs parallel to the panel's", () => {
    expect(radius.panel - space.sm).toBe(radius.card);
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
