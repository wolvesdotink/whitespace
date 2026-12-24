// A finger that swipes, for screens under the testing library.

import { act } from "@testing-library/react-native";

type Point = { readonly x: number; readonly y: number };

function touchAt(to: Point, at: number, from: Point, since: number, fingers: number) {
  return {
    nativeEvent: { touches: Array(fingers).fill({ pageX: to.x, pageY: to.y }) },
    touchHistory: {
      numberActiveTouches: fingers,
      indexOfSingleActiveTouch: 0,
      mostRecentTimeStamp: at,
      touchBank: [
        {
          touchActive: true,
          startPageX: from.x,
          startPageY: from.y,
          startTimeStamp: since,
          currentPageX: to.x,
          currentPageY: to.y,
          currentTimeStamp: at,
          previousPageX: from.x,
          previousPageY: from.y,
          previousTimeStamp: since,
        },
      ],
    },
  };
}

/**
 * Moves a finger, or several, over `view` by `dx` and `dy`, and lifts it, through the
 * responder events the platform sends the view. The testing library sends
 * none to a view that becomes the responder only once a finger moved, so
 * this hands them over itself, and stops where the view does not want the
 * finger.
 */
export async function swipe(
  view: { readonly props: Record<string, unknown> },
  dx: number,
  dy = 0,
  fingers = 1,
): Promise<void> {
  const send = (event: string, touch: ReturnType<typeof touchAt>): unknown => {
    const handler = view.props[event];
    if (typeof handler !== "function") throw new Error(`the view has no ${event}`);
    return handler(touch);
  };
  const from = { x: 200, y: 200 };
  const to = { x: 200 + dx, y: 200 + dy };
  await act(async () => {
    send("onStartShouldSetResponderCapture", touchAt(from, 1, from, 1, fingers));
    send("onMoveShouldSetResponderCapture", touchAt(to, 2, from, 1, fingers));
    if (send("onMoveShouldSetResponder", touchAt(to, 2, from, 1, fingers)) !== true) return;
    send("onResponderGrant", touchAt(from, 3, from, 3, fingers));
    send("onResponderMove", touchAt(to, 4, from, 3, fingers));
    send("onResponderRelease", touchAt(to, 5, to, 4, fingers));
  });
}
