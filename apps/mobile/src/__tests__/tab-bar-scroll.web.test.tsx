// Runs the app's tabs with react-native-web in a DOM: the feed's scrolling
// shrinks the bar, and keyboard focus entering the tab list grows it.

import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { AccessibilityInfo } from "react-native";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLElement | null = null;

let now = 0;

beforeEach(() => {
  jest.spyOn(Date, "now").mockImplementation(() => now);
  // jsdom has no matchMedia, and react-native-web then reports reduced
  // motion. These tests run as a browser that does not ask for it.
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
});

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
  jest.restoreAllMocks();
});

async function renderApp(url = "/") {
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () => root?.render(<ExpoRoot context={getMockContext(ROUTES)} location={url} />));
}

const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const transform = () => getComputedStyle(byTestId("tab-bar-motion") as HTMLElement).transform;
const FULL = "translateY(0px) scale(1)";

/**
 * Scrolls the feed's element as a browser would, with the sizes jsdom lacks.
 * react-native-web drops scroll events that come sooner than the throttle,
 * so the clock moves on between them.
 */
async function scrollFeed(offset: number) {
  const feed = byTestId("home-scroll") as HTMLElement;
  Object.defineProperty(feed, "scrollHeight", { configurable: true, value: 3000 });
  Object.defineProperty(feed, "offsetHeight", { configurable: true, value: 800 });
  now += 1000;
  await act(async () => {
    feed.scrollTop = offset;
    feed.dispatchEvent(new Event("scroll"));
  });
}

describe("tab bar and scrolling on the web", () => {
  it("shrinks while the feed scrolls down, and grows when keyboard focus enters the tabs", async () => {
    await renderApp("/");
    expect(transform()).toBe(FULL);
    await scrollFeed(400);
    await scrollFeed(600);
    expect(transform()).not.toBe(FULL);
    const home = document.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
    await act(async () => home?.focus());
    expect(transform()).toBe(FULL);
  });
});
