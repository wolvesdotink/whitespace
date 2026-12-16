// Runs the app's real tabs layout and tab bar, and scrolls the home feed, to
// show that a screen's scrolling reaches the bar through useTabBarScroll.

import { tabBarMotion, tabBarScroll } from "@whitespace/ui";
import { router } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import {
  AccessibilityInfo,
  Animated,
  AppState,
  type AppStateStatus,
  Platform,
  StyleSheet,
  View,
} from "react-native";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

let platform: { restore: () => void } | undefined;

const settings = ({ screenReader = false, reduceMotion = false } = {}) => {
  jest.spyOn(AccessibilityInfo, "isScreenReaderEnabled").mockResolvedValue(screenReader);
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(reduceMotion);
};

/**
 * A screen outside the tabs, pushed over them. It exists only in this test,
 * so the typed routes do not know its path.
 */
function DetailScreen() {
  return <View testID="detail" />;
}

const WITH_DETAIL = { ...ROUTES, detail: DetailScreen };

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
  const motion = screen.getByTestId("tab-bar-motion", { includeHiddenElements: true });
  const { style } = motion.props as { style?: object };
  const { transform = [] } = StyleSheet.flatten(style) as { transform?: { scale?: number }[] };
  return transform.some((part) => part.scale !== undefined && part.scale < 1);
};

/** Scrolls a list to `offset` in a 3,000 pt list on an 800 pt screen. */
const scrollTo = (testID: string, offset: number, contentLength = 3000) =>
  act(async () => {
    // The feed stays mounted under a screen pushed over the tabs.
    fireEvent.scroll(screen.getByTestId(testID, { includeHiddenElements: true }), {
      nativeEvent: {
        contentOffset: { x: 0, y: offset },
        contentSize: { width: 390, height: contentLength },
        layoutMeasurement: { width: 390, height: 800 },
      },
    });
  });

const scrollFeedDown = async () => {
  await scrollTo("home-scroll", 400);
  await scrollTo("home-scroll", 600);
};

describe("tab bar and scrolling", () => {
  it("gives the feed the scroll props, throttled to the token", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    expect(screen.getByTestId("home-scroll")).toHaveProp(
      "scrollEventThrottle",
      tabBarMotion.scrollEventIntervalMs,
    );
  });

  it("shrinks while the feed scrolls down and grows when it scrolls up", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    expect(compact()).toBe(false);
    await scrollFeedDown();
    expect(compact()).toBe(true);
    await scrollTo("home-scroll", 500);
    expect(compact()).toBe(false);
  });

  it("grows when the feed reaches the top", async () => {
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await scrollTo("home-scroll", 0);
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
    await scrollTo("home-scroll", 610);
    expect(compact()).toBe(false);
    await scrollTo("home-scroll", 700);
    expect(compact()).toBe(true);
  });

  it("does not shrink for a screen too short to scroll", async () => {
    await renderRouter(ROUTES, { initialUrl: "/explore" });
    // The screen can scroll just under the minimum range. Both offsets are
    // clear of the ends, and the run is past the threshold, so only the
    // minimum range keeps the bar full.
    const content = 800 + tabBarScroll.minRange - 1;
    await scrollTo("not-built-scroll", tabBarScroll.edge + 1, content);
    await scrollTo("not-built-scroll", 2 * tabBarScroll.edge + 1, content);
    expect(compact()).toBe(false);
  });

  it("grows when a screen is pushed over the tabs, and ignores the hidden feed", async () => {
    await renderRouter(WITH_DETAIL, { initialUrl: "/" });
    await scrollFeedDown();
    await act(async () => router.push("/detail" as never));
    expect(screen.getByTestId("detail")).toBeOnTheScreen();
    expect(compact()).toBe(false);
    // The feed glides on under the pushed screen.
    await scrollTo("home-scroll", 900);
    await scrollTo("home-scroll", 1100);
    expect(compact()).toBe(false);
    await act(async () => router.back());
    expect(compact()).toBe(false);
    // Back on screen, a small move from where the feed is now changes
    // nothing, and a run down shrinks the bar again.
    await scrollTo("home-scroll", 1110);
    expect(compact()).toBe(false);
    await scrollTo("home-scroll", 1200);
    expect(compact()).toBe(true);
  });

  it("grows when the app comes back from the background", async () => {
    let onChange: ((state: AppStateStatus) => void) | undefined;
    jest.spyOn(AppState, "addEventListener").mockImplementation((type, listener) => {
      if (type === "change") onChange = listener as (state: AppStateStatus) => void;
      return { remove: () => {} } as ReturnType<typeof AppState.addEventListener>;
    });
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await act(async () => onChange?.("background"));
    await act(async () => onChange?.("active"));
    expect(compact()).toBe(false);
  });

  it("grows at once when Reduce Motion turns on, and needs a new scroll after it turns off", async () => {
    const handlers = new Map<string, (value: boolean) => void>();
    jest.spyOn(AccessibilityInfo, "addEventListener").mockImplementation((event, listener) => {
      handlers.set(event, listener as (value: boolean) => void);
      return { remove: () => {} } as ReturnType<typeof AccessibilityInfo.addEventListener>;
    });
    await renderRouter(ROUTES, { initialUrl: "/" });
    await scrollFeedDown();
    await act(async () => handlers.get("reduceMotionChanged")?.(true));
    expect(compact()).toBe(false);
    await act(async () => handlers.get("reduceMotionChanged")?.(false));
    expect(compact()).toBe(false);
    await scrollTo("home-scroll", 610);
    expect(compact()).toBe(false);
    await scrollTo("home-scroll", 700);
    expect(compact()).toBe(true);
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
        screen.getByTestId("home-scroll").props as {
          contentContainerStyle?: { paddingBottom?: number };
        }
      ).contentContainerStyle?.paddingBottom;
    const before = padding();
    await scrollFeedDown();
    expect(compact()).toBe(true);
    expect(padding()).toBe(before);
  });
});
