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

it("waits a moment for the layout of a root that mounts after the deadline", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  // The bundle started long ago, so the launch deadline has passed already.
  Object.assign(performance, {
    rnStartupTiming: { executeJavaScriptBundleEntryPointStart: -5000 },
  });
  const ROUTES = loadRoutes();
  await renderRouter(ROUTES, { initialUrl: "/" });
  await screen.unmount();
  expect(SplashScreen.hide).not.toHaveBeenCalled();

  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeNull();
  await act(async () => jest.advanceTimersByTime(249));
  expect(SplashScreen.hide).not.toHaveBeenCalled();
  await act(async () => jest.advanceTimersByTime(1));
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
});
