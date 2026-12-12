import { act, fireEvent, renderRouter } from "expo-router/testing-library";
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

it("uses the stationary fade when the motion preference does not answer within 80 ms", async () => {
  jest
    .spyOn(AccessibilityInfo, "isReduceMotionEnabled")
    .mockReturnValue(new Promise<boolean>(() => {}));
  const timing = jest.spyOn(Animated, "timing");
  await renderRouter(loadRoutes(), { initialUrl: "/" });
  await fireEvent(opening() as NonNullable<ReturnType<typeof opening>>, "layout");
  await act(async () => jest.advanceTimersByTime(79));
  expect(openingRuns(timing)).toEqual([]);
  await act(async () => jest.advanceTimersByTime(1));
  expect(openingRuns(timing)).toEqual([150]);
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
});
