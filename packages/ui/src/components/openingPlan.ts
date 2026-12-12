// The timing of the opening, shared by the native and the web animation.
// Not exported from the package; the tests import it directly.

/** How the opening runs, fixed from one sample of the time left as it starts. */
export type OpeningPlan = {
  /** The stationary fade instead of the turn. */
  reduced: boolean;
  /** Scales every duration so the opening ends by the deadline. */
  factor: number;
};

/** Below this much time left, the overlay lifts at once. */
export const OPENING_MIN_BUDGET = 60;
/** Below this much time left, the ring stays still, as with reduced motion. */
export const OPENING_TURN_BUDGET = 260;

const FULL = { reveal: 310, duration: 640 } as const;
const REDUCED = { reveal: 40, duration: 150 } as const;

/** When the app shows through and when the overlay has gone, at full length. */
export function openingTiming(plan: Pick<OpeningPlan, "reduced">) {
  return plan.reduced ? REDUCED : FULL;
}

/** Milliseconds left until the deadline on the performance clock. */
export function remainingUntil(deadline: number | undefined) {
  return (deadline ?? Number.POSITIVE_INFINITY) - performance.now();
}

/**
 * Picks the variant and the scale from one sample of the time left, so the
 * choice and the durations always agree. Returns `undefined` when there is
 * too little time for any opening.
 */
export function planOpening(remaining: number, preference: boolean): OpeningPlan | undefined {
  if (remaining < OPENING_MIN_BUDGET) return undefined;
  const reduced = preference || remaining < OPENING_TURN_BUDGET;
  const { duration } = openingTiming({ reduced });
  return { reduced, factor: Math.min(1, remaining / duration) };
}

// The two ends of the horizon settle together. Keep the frame opaque until
// the mark has nearly gone so it never sits on top of a line of text.
const settle = [0, 0.12, 0.5, 0.84, 0.97, 1];
export const TURN_TIMES = [0, 60, 150, 240, 320, 400];
export const TURN_SCALE = settle.map((amount) => 1 + amount * 0.2);
export const TURN_ROTATION = settle.map((amount) => `${amount * 6}deg`);
/** The mark fades over this window of the turn. */
export const TURN_FADE = [240, 400] as const;
/** The still mark fades over this window of the reduced variant. */
export const STILL_FADE = [0, 65] as const;

type WebAnimation = Pick<Animation, "cancel" | "onfinish" | "oncancel">;

/** The part of a DOM element the web animation uses. */
export type Animatable = {
  animate?: (keyframes: Keyframe[], options: KeyframeAnimationOptions) => WebAnimation;
};

/**
 * Runs the opening with the Web Animations API, so the browser composites it.
 * Calls `onDone` when the fade ends, when something other than the returned
 * cleanup cancels either animation, or at once when an element or the API is
 * missing, so the overlay never stays opaque. Says nothing after the cleanup.
 * Returns the cleanup.
 */
export function animateOnWeb(
  surface: Animatable | null,
  ring: Animatable | null,
  plan: OpeningPlan,
  onDone: () => void,
): () => void {
  if (!surface?.animate || !ring?.animate) {
    onDone();
    return () => {};
  }
  const { reveal, duration } = openingTiming(plan);
  const { factor } = plan;
  let stopping = false;
  const fade = surface.animate([{ opacity: 1 }, { opacity: 0 }], {
    delay: reveal * factor,
    duration: (duration - reveal) * factor,
    fill: "forwards",
    easing: "ease-in-out",
  });
  const [fadeStart, fadeEnd] = plan.reduced ? STILL_FADE : TURN_FADE;
  const motion = plan.reduced
    ? ring.animate([{ opacity: 1 }, { opacity: 0 }], {
        duration: fadeEnd * factor,
        fill: "forwards",
      })
    : ring.animate(
        TURN_TIMES.map((time, i) => ({
          offset: time / fadeEnd,
          transform: `rotate(${TURN_ROTATION[i]}) scale(${TURN_SCALE[i]})`,
          opacity: time <= fadeStart ? 1 : (fadeEnd - time) / (fadeEnd - fadeStart),
        })),
        { duration: fadeEnd * factor, fill: "forwards" },
      );
  const end = () => {
    if (!stopping) onDone();
  };
  fade.onfinish = end;
  fade.oncancel = end;
  // A cancelled ring drops its fill and would sit on the frame at full size.
  motion.oncancel = end;
  return () => {
    stopping = true;
    fade.cancel();
    motion.cancel();
  };
}
