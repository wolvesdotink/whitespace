import { AA_TEXT, composite, contrastRatio, formatHex, parseColor, type Rgba } from "./color";
import { palettes } from "./tokens/colors";
import { MEDIA_FALLBACK_COLOR } from "./tokens/media";

/**
 * Picks the scrim and text colour for pills over a photo.
 *
 * The server sends the dominant colour of each image, and may send its
 * relative luminance. The dominant colour is an average: the pixels under a
 * pill can be anything. So the choice has to hold in the worst case too.
 * Both scrims are opaque enough that their text meets WCAG AA over a pure
 * white and a pure black photo (the token tests check that). This function
 * picks the scrim that stands out from the photo, a dark one on a light
 * photo and a light one on a dark photo, and reports the lowest contrast its
 * text can reach over the photo's colour, white or black.
 */
export type OverlayChoice = {
  scrim: "light" | "dark";
  /** The scrim colour, translucent. */
  scrimColor: string;
  /** The text tone to pass to `Text` and `Icon` on the scrim. */
  tone: "onScrimLight" | "onScrimDark";
  textColor: string;
  /** The lowest contrast of the text over the scrim, on the photo, white or black. */
  worstContrast: number;
};

export type PhotoTone = {
  /** The dominant colour of the image, as `#RRGGBB`. */
  dominantColor: string;
  /** The relative luminance of the image from 0 to 1, if known. It wins over the colour. */
  luminance?: number;
};

// The scrims are the same in both themes, because photos do not follow the
// theme. The token tests check that.
const { scrimDark, onScrimDark, scrimLight, onScrimLight } = palettes.light;

const OPTIONS = [
  { scrim: "dark", scrimColor: scrimDark, tone: "onScrimDark", textColor: onScrimDark },
  { scrim: "light", scrimColor: scrimLight, tone: "onScrimLight", textColor: onScrimLight },
] as const;

/** An opaque grey with a given relative luminance. */
function greyOf(luminance: number): Rgba {
  const l = Math.min(1, Math.max(0, luminance));
  const s = l <= 0.0031308 ? 12.92 * l : 1.055 * l ** (1 / 2.4) - 0.055;
  const c = s * 255;
  return { r: c, g: c, b: c, a: 1 };
}

/** Contrast of text on a scrim that lies on an opaque photo colour. */
function contrastOver(text: string, scrim: string, photo: Rgba): number {
  return contrastRatio(text, formatHex(composite(parseColor(scrim), photo)));
}

const WHITE: Rgba = { r: 255, g: 255, b: 255, a: 1 };
const BLACK: Rgba = { r: 0, g: 0, b: 0, a: 1 };

const DOMINANT_COLOR = /^#[0-9A-Fa-f]{6}$/;

/**
 * The dominant colour of a photo as the card may use it. The server sends
 * `#RRGGBB`. Anything else, such as another colour format, a channel out of
 * range or a value that is not a string, gives `MEDIA_FALLBACK_COLOR`. This
 * is the only place that checks the value, and it never throws.
 */
export function dominantColorOf(value: unknown): string {
  return typeof value === "string" && DOMINANT_COLOR.test(value)
    ? value.toUpperCase()
    : MEDIA_FALLBACK_COLOR;
}

/**
 * Chooses the overlay for a photo. A colour that is not `#RRGGBB` counts as
 * `MEDIA_FALLBACK_COLOR`, the mid grey that `MediaCard` also shows, so a bad
 * value from the server still gives a readable overlay.
 */
export function overlayFor({ dominantColor, luminance }: PhotoTone): OverlayChoice {
  const photo =
    luminance !== undefined && Number.isFinite(luminance)
      ? greyOf(luminance)
      : parseColor(dominantColorOf(dominantColor));
  const scored = OPTIONS.map((option) => {
    const under = composite(parseColor(option.scrimColor), photo);
    return {
      ...option,
      // How far the pill stands out from the photo: a light pill on a dark
      // photo, a dark pill on a light one.
      visibility: contrastRatio(formatHex(under), formatHex(photo)),
      worstContrast: Math.min(
        contrastOver(option.textColor, option.scrimColor, photo),
        contrastOver(option.textColor, option.scrimColor, WHITE),
        contrastOver(option.textColor, option.scrimColor, BLACK),
      ),
    };
  });
  // Prefer the pill that stands out from the photo, among those whose text
  // meets AA in the worst case. If neither does, which the token tests rule
  // out, take the one with the better text.
  const readable = scored.filter((option) => option.worstContrast >= AA_TEXT);
  const pool = readable.length > 0 ? readable : scored;
  const key = readable.length > 0 ? "visibility" : "worstContrast";
  const [best] = pool.sort((a, b) => b[key] - a[key]) as [(typeof scored)[number]];
  const { visibility: _, ...choice } = best;
  return choice;
}
