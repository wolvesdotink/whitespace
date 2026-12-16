import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import * as SplashScreen from "expo-splash-screen";
import { AccessibilityInfo } from "react-native";
import { captureAbove, loadRoutes, opening } from "../testing/opening";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

// A refused call must not become an unhandled rejection at startup.
jest.mock("expo-splash-screen", () => ({
  preventAutoHideAsync: jest.fn(() => {
    const refused = Promise.reject(new Error("no splash"));
    jest.spyOn(refused, "catch");
    return refused;
  }),
  setOptions: jest.fn(),
  hide: jest.fn(),
}));

beforeEach(() => {
  jest.useFakeTimers();
});

afterEach(() => {
  jest.useRealTimers();
});

it("catches a refused splash hold so startup goes on", () => {
  loadRoutes();
  const refused = jest.mocked(SplashScreen.preventAutoHideAsync).mock.results[0]?.value;
  expect(refused.catch).toHaveBeenCalled();
});

it("mounts the app under the opening, lets the first touch through and never plays it twice", async () => {
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
  const ROUTES = loadRoutes();
  await renderRouter(ROUTES, { initialUrl: "/" });
  expect(opening()).toBeOnTheScreen();
  // Hidden from screen readers, so only the hidden query finds it.
  expect(screen.queryByTestId("opening")).toBeNull();
  expect(screen.getByRole("button", { name: "Home, tab, 1 of 5" })).toBeOnTheScreen();

  // The overlay never becomes the touch target.
  expect(opening()).toHaveProp("pointerEvents", "none");

  // The root ends the opening without claiming the gesture. Without an
  // account the home tab has no action of its own, so the touch goes to a tab.
  const action = screen.getByRole("button", { name: "Explore, tab, 2 of 5" });
  const capture = captureAbove(action);
  let claimed: boolean | undefined;
  await act(async () => {
    claimed = capture();
  });
  expect(claimed).toBe(false);
  expect(opening()).toBeNull();
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
  await fireEvent.press(action);
  expect(screen).toHavePathname("/explore");
  // The tab layer over the bar takes a press as well.
  await fireEvent.press(screen.getByRole("button", { name: "Profile, tab, 5 of 5" }));
  expect(screen).toHavePathname("/profile");

  await screen.unmount();
  await renderRouter(ROUTES, { initialUrl: "/" });
  // The tab bar reads the motion setting on every mount, so the reads do not
  // tell whether the opening ran. The overlay and the splash do.
  expect(opening()).toBeNull();
  expect(SplashScreen.hide).toHaveBeenCalledTimes(1);
});
