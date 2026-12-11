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
  thumbnail: 16,
  card: 28,
  panel: 36,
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
  gutter: space.sm,
  mediaInset: "sm",
  pressedOpacity: 0.72,
  emptyAspect: 4 / 3,
  emptyDisc: 64,
  orbits: [
    { size: 88, angle: "132deg" },
    { size: 112, angle: "-56deg" },
    { size: 164, angle: "42deg" },
    { size: 232, angle: "-135deg" },
    { size: 312, angle: "76deg" },
    { size: 400, angle: "-85deg" },
  ],
  maxContentWidth: 560,
} as const;

/** Icon sizes. Icons are drawn on a 24 pt grid with 2 pt strokes. */
export const iconSize = {
  small: 20,
  medium: 24,
} as const;

export type IconSize = keyof typeof iconSize;

/** The stroke width of icons at their drawn size. */
export const strokeWidth = 2;

/** Avatar diameters. `story` is the preview in the story row. */
export const avatarSize = {
  small: 40,
  story: 48,
  featured: 64,
  large: 96,
} as const;

export type AvatarSize = keyof typeof avatarSize;

/**
 * The ring around a story preview. An unopened story has a thick ring and an
 * opened one a thin ring, so the state shows in the shape and not in colour
 * alone. `gap` is the space between the ring and the avatar.
 */
export const storyRing = {
  unopened: 3,
  opened: 1,
  gap: 2,
  /** The round add badge on "your story". */
  badge: 24,
  /** The width of one preview with its name, which truncates to fit. */
  itemWidth: 76,
} as const;

/** The tab bar. The primary action in its centre is a larger round button. */
export const tabBar = {
  primarySize: 48,
} as const;

/** The height of avatar initials as a share of the avatar's diameter. */
export const avatarInitialsRatio = 0.4;

/** Border widths for outlined controls. */
export const borderWidth = {
  thin: 1,
} as const;

/** Widths of the logo mark. */
export const logoSize = {
  /** At the top of a screen, next to its content. */
  header: 88,
} as const;
