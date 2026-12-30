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
  /** A text field of one line, whose ends are almost round. */
  field: 24,
  card: 28,
  /** A message, and its corners toward another one by the same person. */
  bubble: 22,
  bubbleJoined: 6,
  panel: 36,
  pill: 999,
} as const;

export type RadiusName = keyof typeof radius;

/** Touch targets. Nothing a finger can press is smaller than `min` in either direction. */
export const touch = {
  min: 44,
  /** The height of a pill and of a round button that stands beside one. */
  control: 48,
} as const;

/**
 * Layout. Screens are designed for a 360 pt wide phone. On wider screens the
 * content keeps a readable width and centres.
 */
export const layout = {
  baseWidth: 360,
  gutter: space.md,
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

/** The tile behind the icon of a row that leads somewhere. */
export const rowTile = {
  size: 44,
  radius: 14,
} as const;

/** Avatar sizes. `tiny` stands beside a message, `row` heads a chat, `story` stands in the story row, `page` heads a page. */
export const avatarSize = {
  tiny: 28,
  small: 40,
  row: 52,
  story: 64,
  page: 104,
} as const;

export type AvatarSize = keyof typeof avatarSize;

/**
 * The ring around the preview of an unopened story; an opened one has none.
 * `gap` is the space between the ring and the avatar.
 */
export const storyRing = {
  width: 2,
  gap: 3,
  /** The round add badge on "your story" when it shows your photo. */
  badge: 24,
  /** The width of one preview with its name, which truncates to fit. */
  itemWidth: 80,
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
 * The tab bar. `slot` is the height of a tab and the diameter of the disc
 * behind the selected icon. `apart` is the gap between the capsule and the
 * tab that stands beside it, and below `narrow` points nothing does: on a
 * phone zoomed to 200 percent all tabs share one capsule.
 */
export const tabBar = {
  slot: 52,
  apart: space.sm,
  narrow: 240,
} as const;

/**
 * The compact form of the tab bar. While someone scrolls down a list, the
 * capsule shrinks to `scale` around its bottom centre and lowers by `lower`,
 * so the content gets more room. Every tab stays in it. Both are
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
