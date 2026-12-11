/**
 * Timings and curves. Components read these and never write a duration or a
 * spring of their own.
 */

/**
 * The change between the tab bar's full and compact forms. iOS and Android
 * play `spring` on the native driver. The web plays a CSS transition of
 * `durationMs` with `easing`, which the browser runs on the compositor. The
 * spring is just under critical damping, so it settles with no visible bounce.
 */
export const tabBarMotion = {
  spring: { stiffness: 380, damping: 36, mass: 1 },
  durationMs: 260,
  easing: "cubic-bezier(0.2, 0.8, 0.2, 1)",
  /**
   * How often a scrolling list tells the bar where it is. The bar only
   * changes form after many points of scroll, so it does not need every frame.
   */
  scrollEventIntervalMs: 32,
} as const;
