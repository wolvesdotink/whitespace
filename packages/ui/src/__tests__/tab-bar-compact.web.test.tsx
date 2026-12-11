// Runs with react-native-web in a DOM: the compact form on the web, where a
// CSS transition moves the bar and keyboard focus grows it.

import { act, type ReactNode } from "react";
import { AccessibilityInfo } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { COMPACT_HIT_SLOP, TabBar, type TabBarItem } from "../components/TabBar";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";
import { tabBarMotion } from "../tokens/motion";
import { tabBarCompact } from "../tokens/scale";

// The icons are covered by the native tests. Their SVG package needs an asset
// registry that the web preset does not map.
jest.mock("../icons/Icon", () => ({ Icon: () => null }));

type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ITEMS: TabBarItem[] = [
  { key: "home", label: "Home", icon: "home" },
  { key: "explore", label: "Explore", icon: "compass" },
  { key: "create", label: "Create", icon: "create" },
  { key: "messages", label: "Messages", icon: "message" },
  { key: "profile", label: "Profile", icon: "user" },
];

let root: Root | null = null;
let container: HTMLElement | null = null;

// jsdom has no matchMedia, and react-native-web then reports reduced motion.
// Each test says what the browser prefers.
const prefersReducedMotion = (value: boolean) =>
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(value);

beforeEach(() => {
  prefersReducedMotion(false);
});

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
  jest.restoreAllMocks();
});

async function show(compact: boolean, onExpand = jest.fn()) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>
          <TabBar
            items={ITEMS}
            selectedKey="home"
            onSelect={jest.fn()}
            onExpand={onExpand}
            compact={compact}
            positionLabel={(item) => item.label}
            testID="bar"
          />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  return onExpand;
}

const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const motion = () => byTestId("bar-motion") as HTMLElement;
const tab = (key: string) => byTestId(`tab-${key}`) as HTMLElement;

describe("TabBar compact form on the web", () => {
  it("shrinks and lowers with a CSS transition on the transform", async () => {
    await show(true);
    const style = getComputedStyle(motion());
    expect(style.transform).toBe(
      `translateY(${tabBarCompact.lower}px) scale(${tabBarCompact.scale})`,
    );
    expect(style.transitionProperty).toBe("transform");
    expect(style.transitionDuration).toBe(`${tabBarMotion.durationMs}ms`);
    expect(style.opacity).toBe("");
  });

  it("is full when not asked to shrink", async () => {
    await show(false);
    expect(getComputedStyle(motion()).transform).toBe("translateY(0px) scale(1)");
    expect(byTestId("tab-home-slop")).toBeNull();
  });

  it("widens each compact tab's target with a box inside it", async () => {
    await show(true);
    for (const item of ITEMS) {
      const slop = byTestId(`tab-${item.key}-slop`) as HTMLElement;
      expect(tab(item.key).contains(slop)).toBe(true);
      expect(slop.getAttribute("aria-hidden")).toBe("true");
      const style = getComputedStyle(slop);
      expect(style.position).toBe("absolute");
      expect(style.top).toBe(`${-COMPACT_HIT_SLOP}px`);
      expect(style.bottom).toBe(`${-COMPACT_HIT_SLOP}px`);
    }
  });

  it("stays full when the browser prefers reduced motion", async () => {
    prefersReducedMotion(true);
    await show(true);
    expect(getComputedStyle(motion()).transform).toBe("translateY(0px) scale(1)");
  });

  it("keeps the tab roles, names and selected state", async () => {
    await show(true);
    const tabs = Array.from(document.querySelectorAll<HTMLElement>('[role="tab"]'));
    expect(tabs.map((t) => t.getAttribute("aria-label"))).toEqual(ITEMS.map((i) => i.label));
    expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual([
      "true",
      "false",
      "false",
      "false",
      "false",
    ]);
  });

  it("grows when keyboard focus enters the tab list, and asks the caller to stop shrinking it", async () => {
    const onExpand = await show(true);
    await act(async () => tab("home").focus());
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(getComputedStyle(motion()).transform).toBe("translateY(0px) scale(1)");
  });

  it("stays full while focus moves between tabs, and may shrink once focus leaves", async () => {
    await show(true);
    const outside = document.createElement("button");
    document.body.append(outside);
    await act(async () => tab("home").focus());
    await act(async () => tab("explore").focus());
    expect(getComputedStyle(motion()).transform).toBe("translateY(0px) scale(1)");
    await act(async () => outside.focus());
    // The caller still asks for the compact form in this test.
    expect(getComputedStyle(motion()).transform).toBe(
      `translateY(${tabBarCompact.lower}px) scale(${tabBarCompact.scale})`,
    );
    outside.remove();
  });

  it("leaves the form to the scroll when a click focuses a tab", async () => {
    const onExpand = await show(true);
    const matches = Element.prototype.matches;
    jest.spyOn(Element.prototype, "matches").mockImplementation(function (
      this: Element,
      selector: string,
    ) {
      return selector === ":focus-visible" ? false : matches.call(this, selector);
    });
    await act(async () => tab("home").focus());
    expect(onExpand).not.toHaveBeenCalled();
  });
});
