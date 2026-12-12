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

it("hides the splash at the deadline when the next root never reports its layout", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  const ROUTES = loadRoutes();
  await renderRouter(ROUTES, { initialUrl: "/" });
  await screen.unmount();

  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeNull();
  await act(async () => jest.advanceTimersByTime(849 - performance.now()));
  expect(SplashScreen.hide).not.toHaveBeenCalled();
  await act(async () => jest.advanceTimersByTime(1));
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
});
