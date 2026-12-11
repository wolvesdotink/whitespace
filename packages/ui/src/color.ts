/**
 * Colour arithmetic for the contrast checks. It reads the two formats the
 * tokens use: `#RRGGBB` and `rgba(r, g, b, a)`.
 */
export type Rgba = { r: number; g: number; b: number; a: number };

export function parseColor(value: string): Rgba {
  const hex = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(value);
  if (hex) {
    const [r, g, b] = hex.slice(1).map((h) => Number.parseInt(h, 16)) as [number, number, number];
    return { r, g, b, a: 1 };
  }
  const rgba = /^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/.exec(value);
  if (rgba) {
    const [r, g, b, a] = rgba.slice(1).map(Number) as [number, number, number, number];
    return { r, g, b, a };
  }
  throw new Error(`Unsupported colour: ${value}`);
}

/** Lays a translucent colour over an opaque one. */
export function composite(top: Rgba, bottom: Rgba): Rgba {
  const mix = (t: number, b: number) => t * top.a + b * (1 - top.a);
  return { r: mix(top.r, bottom.r), g: mix(top.g, bottom.g), b: mix(top.b, bottom.b), a: 1 };
}

/** Relative luminance as WCAG 2 defines it. */
export function luminance({ r, g, b }: Rgba): number {
  const channel = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

/**
 * The WCAG 2 contrast ratio of a foreground on a background, from 1 to 21.
 * A translucent foreground is first laid over the background.
 */
export function contrastRatio(foreground: string, background: string): number {
  const bg = parseColor(background);
  if (bg.a !== 1) throw new Error(`Background must be opaque: ${background}`);
  const fg = composite(parseColor(foreground), bg);
  const [light, dark] = [luminance(fg), luminance(bg)].sort((x, y) => y - x) as [number, number];
  return (light + 0.05) / (dark + 0.05);
}

/** WCAG 2 AA for normal text. */
export const AA_TEXT = 4.5;

/** Writes an opaque colour as `#RRGGBB`. */
export function formatHex({ r, g, b }: Rgba): string {
  const hex = (c: number) => Math.round(c).toString(16).padStart(2, "0").toUpperCase();
  return `#${hex(r)}${hex(g)}${hex(b)}`;
}
