import { webElement } from "@whitespace/ui";
import { type RefObject, useMemo, useRef } from "react";
import { type GestureResponderHandlers, PanResponder } from "react-native";

/**
 * How far a finger moves before it lifts for a swipe to count: far enough
 * that a scroll of the list that drifts sideways does not.
 */
const SWIPE_DISTANCE = 40;

/**
 * Where a swipe leads when a finger lifts after moving `dx` sideways: 1 to
 * what comes next, -1 to what came before, 0 for a move shorter than
 * `SWIPE_DISTANCE`. A swipe towards the start of the line leads on, so in a
 * layout from right to left it goes the other way.
 */
export function swipeStep(dx: number, rightToLeft: boolean): -1 | 0 | 1 {
  if (Math.abs(dx) < SWIPE_DISTANCE) return 0;
  return (rightToLeft ? dx > 0 : dx < 0) ? 1 : -1;
}

/** What a swipe does. One that is not named stays with what lies in the view. */
export type Swipes = {
  onTurn?: ((step: 1 | -1) => void) | undefined;
  onDown?: (() => void) | undefined;
};

/**
 * Swipes with one finger on the view that takes `panHandlers`. They act as
 * the finger lifts, and nothing follows it. A press that began on a slider
 * stays the slider's.
 *
 * `swiped` says whether the last press became a swipe: a browser clicks where
 * the mouse lets go, so what a tap does asks it first. It then sets it to
 * false, since a screen reader's click comes without a press before it.
 */
export function useSwipe(
  swipes: Swipes,
  rightToLeft: boolean,
): { panHandlers: GestureResponderHandlers; swiped: RefObject<boolean> } {
  const latest = useRef({ ...swipes, rightToLeft });
  latest.current = { ...swipes, rightToLeft };
  const swiped = useRef(false);
  const onSlider = useRef(false);
  const { panHandlers } = useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponderCapture: (event) => {
          swiped.current = false;
          onSlider.current = webElement(event.target)?.matches("input") ?? false;
          return false;
        },
        onMoveShouldSetPanResponder: (_, { dx, dy, numberActiveTouches }) => {
          if (onSlider.current || numberActiveTouches !== 1) return false;
          const { onTurn, onDown } = latest.current;
          const sideways = Math.abs(dx) > 10 && Math.abs(dx) > 2 * Math.abs(dy);
          const down = dy > 10 && dy > 2 * Math.abs(dx);
          return (onTurn !== undefined && sideways) || (onDown !== undefined && down);
        },
        onPanResponderGrant: () => {
          swiped.current = true;
        },
        onPanResponderRelease: (_, { dx, dy }) => {
          const { onTurn, onDown, rightToLeft: mirrored } = latest.current;
          if (Math.abs(dx) < Math.abs(dy)) {
            if (dy >= SWIPE_DISTANCE) onDown?.();
            return;
          }
          const step = swipeStep(dx, mirrored);
          if (step !== 0) onTurn?.(step);
        },
      }),
    [],
  );
  return { panHandlers, swiped };
}
