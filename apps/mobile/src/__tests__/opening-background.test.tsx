import { act, renderRouter, screen } from "expo-router/testing-library";
import * as SplashScreen from "expo-splash-screen";
import { AccessibilityInfo, AppState } from "react-native";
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

it("ends the opening when the app goes to the background while it shows", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  const changes = jest.spyOn(AppState, "addEventListener");
  await renderRouter(loadRoutes(), { initialUrl: "/" });
  expect(opening()).toBeOnTheScreen();
  const listeners = changes.mock.calls.filter(([event]) => event === "change");
  expect(listeners.length).toBeGreaterThan(0);
  await act(async () => {
    for (const [, listener] of listeners) listener("background");
  });
  expect(opening()).toBeNull();
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
  await act(async () => {
    for (const [, listener] of listeners) listener("active");
  });
  expect(opening()).toBeNull();
  expect(screen.getByRole("button", { name: "Home, tab, 1 of 4" })).toBeOnTheScreen();
});
