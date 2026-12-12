import { act, renderRouter } from "expo-router/testing-library";
import * as SplashScreen from "expo-splash-screen";
import { AccessibilityInfo, Animated } from "react-native";
import { loadRoutes, opening, openingRuns } from "../testing/opening";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

jest.mock("expo-splash-screen", () => ({
  preventAutoHideAsync: jest.fn(() => Promise.resolve(true)),
  setOptions: jest.fn(),
  hide: jest.fn(),
}));

beforeEach(() => {
  jest.useFakeTimers();
});

afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

it("uncovers the app and hides the splash at the deadline when the overlay never lays out", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  const timing = jest.spyOn(Animated, "timing");
  // The root budgets 850 ms from bundle start, which is now on the fake clock.
  const ROUTES = loadRoutes();
  await renderRouter(ROUTES, { initialUrl: "/" });
  await act(async () => jest.advanceTimersByTime(849 - performance.now()));
  expect(opening()).toBeOnTheScreen();
  expect(SplashScreen.hide).not.toHaveBeenCalled();
  await act(async () => jest.advanceTimersByTime(1));
  expect(opening()).toBeNull();
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
  // No layout, so no animation ever ran.
  expect(openingRuns(timing)).toEqual([]);
});
