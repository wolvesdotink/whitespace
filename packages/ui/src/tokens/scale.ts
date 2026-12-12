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

/**
 * Corner radii. A photo inset in a panel by `space.sm` takes `card`, which is
 * `panel` minus that inset, so the two curves run in parallel. Pills and the
 * tab bar are fully round.
 */
export const radius = {
  thumbnail: 16,
  card: 28,
  panel: 36,
  pill: 999,
} as const;

export type RadiusName = keyof typeof radius;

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

/** Avatar sizes. `story` is the rounded square in the story row. */
export const avatarSize = {
  small: 32,
  story: 56,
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
  /** The round add badge on "your story" when it shows your photo. */
  badge: 20,
  /** The width of one preview with its name, which truncates to fit. */
  itemWidth: 72,
} as const;

/** The height of avatar initials as a share of the avatar's diameter. */
export const avatarInitialsRatio = 0.4;

/** Border widths for outlined controls. */
export const borderWidth = {
  thin: 1,
} as const;

/** Widths of the logo mark. */
export const logoSize = {
  /**
   * In the opening. The splash in apps/mobile/app.json and the web launch
   * layer in apps/mobile/public/index.html use the same width; a test in
   * apps/mobile checks it.
   */
  opening: 144,
} as const;

/**
 * The compact form of the tab bar. While someone scrolls down a list, the
 * capsule shrinks to `scale` around its bottom centre and lowers by `lower`,
 * so the content gets more room. All five tabs stay in it. Both are
 * transforms, so the bar's layout, and the room screens reserve for it, stay
 * the same in both forms.
 */
export const tabBarCompact = {
  scale: 0.8,
  lower: space.xs,
} as const;

/**
 * How a list's scrolling changes the tab bar's form, in points of scroll.
 * The bar shrinks after the list has moved `shrinkAfter` down without
 * turning, and grows after it has moved `growAfter` back up. The two differ,
 * so a small turn of the finger does not make the bar twitch. Within `edge`
 * of either end of the list the bar is full. A list that can scroll less than
 * `minRange` never shrinks the bar.
 */
export const tabBarScroll = {
  shrinkAfter: space.xl,
  growAfter: space.lg,
  edge: space.xl,
  minRange: 2 * space.xxxl,
} as const;
