import { act, renderRouter, screen } from "expo-router/testing-library";
import * as SplashScreen from "expo-splash-screen";
import { AccessibilityInfo } from "react-native";
import { loadRoutes, opening } from "../testing/opening";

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

it("hides the splash when the root mounts again before the opening laid out", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  const ROUTES = loadRoutes();
  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeOnTheScreen();
  await screen.unmount();
  // The old root takes its deadline with it, so only the next root decides.
  await act(async () => jest.advanceTimersByTime(2000));
  expect(SplashScreen.hide).not.toHaveBeenCalled();

  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeNull();
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
});
