// Runs the app's real tabs layout and tab bar, and scrolls the home feed, to
// show that a screen's scrolling reaches the bar through useTabBarScroll.

import { tabBarMotion } from "@whitespace/ui";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { AccessibilityInfo, Animated, Platform, StyleSheet } from "react-native";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

let platform: { restore: () => void } | undefined;

const settings = ({ screenReader = false, reduceMotion = false } = {}) => {
  jest.spyOn(AccessibilityInfo, "isScreenReaderEnabled").mockResolvedValue(screenReader);
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(reduceMotion);
};

// Android names each tab by its label and gives it the tab role, which keeps
// the queries short.
beforeEach(() => {
  platform = jest.replaceProperty(Platform, "OS", "android");
  settings();
  // The native driver runs the spring outside JavaScript, and Jest has no
  // native side, so the stand-in jumps to the end.
  jest.spyOn(Animated, "spring").mockImplementation((value, config) => ({
    start: (done?: (result: { finished: boolean }) => void) => {
      (value as Animated.Value).setValue(config.toValue as number);
      done?.({ finished: true });
    },
    stop: () => {},
    reset: () => {},
  }));
});
afterEach(() => {
  platform?.restore();
  jest.restoreAllMocks();
});

const tab = (name: string) => screen.getByRole("tab", { name });
/** Whether the bar is in its compact form: its capsule is scaled down. */
const compact = () => {
  const { style } = screen.getByTestId("tab-bar-motion").props as { style?: object };
  const { transform = [] } = StyleSheet.flatten(style) as { transform?: { scale?: number }[] };
  return transform.some((part) => part.scale !== undefined && part.scale < 1);
};

/** Scrolls a list to `offset` in a 3,000 pt list on an 800 pt screen. */
const scrollTo = (testID: string, offset: number, contentLength = 3000) =>
  act(async () => {
    fireEvent.scroll(screen.getByTestId(testID), {
      nativeEvent: {
        contentOffset: { x: 0, y: offset },
        contentSize: { width: 390, height: contentLength },
        layoutMeasurement: { width: 390, height: 800 },
      },
    });
  });

const scrollFeedDown = async () => {
  await scrollTo("home-feed", 400);
  await scrollTo("home-feed", 600);
};

describe("tab bar and scrolling", () => {
  it("gives the feed the scroll props, throttled to the token", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    expect(screen.getByTestId("home-feed")).toHaveProp(
      "scrollEventThrottle",
      tabBarMotion.scrollEventIntervalMs,
    );
  });

  it("shrinks while the feed scrolls down and grows when it scrolls up", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    expect(compact()).toBe(false);
    await scrollFeedDown();
    expect(compact()).toBe(true);
    await scrollTo("home-feed", 500);
    expect(compact()).toBe(false);
  });

  it("grows when the feed reaches the top", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await scrollTo("home-feed", 0);
    expect(compact()).toBe(false);
  });

  it("grows when a compact tab is pressed, and opens that tab at once", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await fireEvent.press(tab("Explore"));
    expect(compact()).toBe(false);
    expect(screen).toHavePathname("/explore");
  });

  it("grows when the open tab is pressed on the compact bar", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await fireEvent.press(tab("Home"));
    expect(compact()).toBe(false);
    expect(screen).toHavePathname("/");
  });

  it("keeps the feed's place when the user comes back to it", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await fireEvent.press(tab("Explore"));
    await fireEvent.press(tab("Home"));
    expect(compact()).toBe(false);
    // The feed is still 600 pt down: a small move does nothing, and a run
    // down from there shrinks the bar again.
    await scrollTo("home-feed", 610);
    expect(compact()).toBe(false);
    await scrollTo("home-feed", 700);
    expect(compact()).toBe(true);
  });

  it("does not shrink for a screen too short to scroll", async () => {
    await renderRouter(ROUTES, { initialUrl: "/explore" });
    // The screen can scroll 40 pt, less than the minimum range.
    await scrollTo("not-built-scroll", 40, 840);
    expect(compact()).toBe(false);
  });

  it("stays full while a screen reader runs", async () => {
    settings({ screenReader: true });
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    expect(compact()).toBe(false);
  });

  it("stays full with Reduce Motion on", async () => {
    settings({ reduceMotion: true });
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    expect(compact()).toBe(false);
  });

  // The compact form is a transform, so the room the feed reserves is the
  // full bar's, and the last item clears the bar in either form.
  it("keeps the room the feed reserves for the bar when it shrinks", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    const padding = () =>
      (
        screen.getByTestId("home-feed").props as {
          contentContainerStyle?: { paddingBottom?: number };
        }
      ).contentContainerStyle?.paddingBottom;
    const before = padding();
    await scrollFeedDown();
    expect(compact()).toBe(true);
    expect(padding()).toBe(before);
  });
});
