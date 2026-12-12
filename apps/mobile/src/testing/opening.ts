// Helpers for the tests of the startup opening. Each test file is one JS
// runtime, so each scenario that needs a fresh launch has its own file.
import { screen } from "expo-router/testing-library";

/**
 * Loads the app's routes. Call it after `jest.useFakeTimers()`, so the
 * root's startup deadline is on the fake clock.
 */
export function loadRoutes() {
  return (require("./routes") as typeof import("./routes")).ROUTES;
}

/** The overlay, which hides itself from screen readers. */
export const opening = () => screen.queryByTestId("opening", { includeHiddenElements: true });

type Capture = () => boolean;
type Node = { props: { onStartShouldSetResponderCapture?: unknown }; parent: Node | null };

/** The nearest responder capture handler above an element, as React Native would call it. */
export function captureAbove(element: Node): Capture {
  let node: Node | null = element;
  while (node && typeof node.props.onStartShouldSetResponderCapture !== "function") {
    node = node.parent;
  }
  if (!node) throw new Error("No responder capture handler above the element.");
  return node.props.onStartShouldSetResponderCapture as Capture;
}

type TimingCall = [unknown, { toValue?: unknown }];

/** The opening's runs among all Animated.timing calls: its clock runs to 640 or 150. */
export function openingRuns(timing: { mock: { calls: unknown[][] } }) {
  return (timing.mock.calls as TimingCall[])
    .map(([, config]) => config.toValue)
    .filter((value) => value === 640 || value === 150);
}
