/**
 * Size tokens in density-independent points. Components read these and never
 * write a number of their own.
 */

/** Spacing on a 4 pt grid. The layout is calm, so it leans on the large steps. */
export const space = {
  none: 0,
  xs: 4,
  sm: 8,
  md: 12,
  lg: 16,
  xl: 24,
  xxl: 32,
  xxxl: 48,
} as const;

export type SpaceName = keyof typeof space;

/** Corner radii. Panels and cards use 28 to 36 pt, pills are fully round. */
export const radius = {
  card: 28,
  panel: 32,
  sheet: 36,
  pill: 999,
} as const;

/** Touch targets. Nothing a finger can press is smaller than `min` in either direction. */
export const touch = {
  min: 44,
} as const;

/**
 * Layout. Screens are designed for a 360 pt wide phone. On wider screens the
 * content keeps a readable width and centres.
 */
export const layout = {
  baseWidth: 360,
  gutter: space.xl,
  maxContentWidth: 560,
} as const;

/** Icon sizes. Icons are drawn on a 24 pt grid with 2 pt strokes. */
export const iconSize = {
  small: 20,
  medium: 24,
} as const;

export type IconSize = keyof typeof iconSize;

/** The stroke width of icons and the logo at their drawn size. */
export const strokeWidth = 2;
