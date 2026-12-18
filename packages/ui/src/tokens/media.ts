/**
 * The aspect ratios a photo card can have, as width divided by height. The
 * composer crops to these, and `MediaCard` clamps any other ratio to the
 * nearest one. This is the only place that lists them.
 */
export const MEDIA_ASPECT_RATIOS = {
  portrait: 4 / 5,
  square: 1,
  landscape: 16 / 9,
  story: 9 / 16,
} as const;

/**
 * Fills a photo card, and stands in for the photo when the overlay is
 * chosen, when the server's dominant colour is not `#RRGGBB`. A mid grey,
 * with a relative luminance of about 0.18.
 */
export const MEDIA_FALLBACK_COLOR = "#767676";

/**
 * How many lines a pill on a photo may take before it truncates. The two
 * overlay edges of a card share its height, so pills must stay short: with
 * one line, a pill at the top and one at the bottom fit a 16:9 card on a
 * 360 pt screen up to a font scale of about 3.4. The full text stays
 * available to screen readers.
 */
export const MEDIA_OVERLAY_LINES = 1;

export type MediaAspect = keyof typeof MEDIA_ASPECT_RATIOS;

/**
 * Returns the allowed aspect ratio nearest to a width-to-height ratio.
 * Distance is measured on a log scale, so 2:1 and 1:2 are equally far from
 * square. A ratio that is not a positive finite number counts as square.
 */
export function nearestAspect(ratio: number): MediaAspect {
  const target = Number.isFinite(ratio) && ratio > 0 ? Math.log(ratio) : 0;
  let best: MediaAspect = "square";
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const [name, value] of Object.entries(MEDIA_ASPECT_RATIOS) as [MediaAspect, number][]) {
    const distance = Math.abs(Math.log(value) - target);
    if (distance < bestDistance) {
      best = name;
      bestDistance = distance;
    }
  }
  return best;
}

/**
 * Where a text post changes layout, counted in graphemes, which is what a
 * reader sees as characters. Short text renders in display type. Text up to
 * `bodyMax` renders in full in body type. Longer text, or text with a title,
 * becomes an article card that shows an excerpt of `excerptLength`.
 */
export const TEXT_POST_LAYOUT = {
  displayMax: 120,
  bodyMax: 600,
  excerptLength: 280,
} as const;

/**
 * The longer side, in pixels, at which `Photo` draws a blurhash. The hash
 * holds at most 9 by 9 waves of colour, so more pixels add no detail; the
 * platform scales the small picture up smoothly.
 */
export const PHOTO_PLACEHOLDER_SIDE = 32;

/**
 * The share of the screen's height a photo in a post may take at most. A
 * taller photo gets narrower, so the whole photo and the line above it fit
 * on one screen: at 360 by 780 a 9:16 photo is 546 pt high and 307 pt wide,
 * nearly the width of the panel's inset. It follows the screen, not the
 * window: a phone's browser changes the window's height when its address
 * bar hides on scroll, and every photo would change its height with it.
 */
export const PHOTO_MAX_SCREEN_SHARE = 0.7;

/**
 * The tallest a photo in a post may be, in points, on any screen. At the
 * feed's widest column of 560 pt a 4:5 photo is 700 pt high, so only the
 * 3:4 and 9:16 ones get narrower on a desktop; on a tall monitor a photo
 * gets no taller than a column is wide by much, and the next post stays in
 * reach.
 */
export const PHOTO_MAX_HEIGHT = 720;
