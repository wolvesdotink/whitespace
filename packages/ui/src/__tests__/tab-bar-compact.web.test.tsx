// Runs with react-native-web in a DOM: the compact form on the web, where a
// CSS transition moves the bar and keyboard focus grows it.

import { act, type ReactNode, useState } from "react";
import { AccessibilityInfo } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { TabBar, type TabBarItem } from "../components/TabBar";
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

let setCompact: (compact: boolean) => void = () => {};
/** The order of the calls the bar makes, such as "expand" then "select:home". */
let calls: string[] = [];

function Harness({ initial, onExpand }: { initial: boolean; onExpand: () => void }) {
  const [compact, set] = useState(initial);
  setCompact = set;
  return (
    <TabBar
      items={ITEMS}
      selectedKey="home"
      onSelect={(key) => calls.push(`select:${key}`)}
      onExpand={() => {
        calls.push("expand");
        onExpand();
      }}
      compact={compact}
      positionLabel={(item) => item.label}
      testID="bar"
    />
  );
}

async function show(compact: boolean, onExpand = jest.fn()) {
  calls = [];
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>
          <Harness initial={compact} onExpand={onExpand} />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  return onExpand;
}

/** Makes `:focus-visible` false, as after a click, so focus reads as from a pointer. */
function pointerFocus() {
  const matches = Element.prototype.matches;
  jest.spyOn(Element.prototype, "matches").mockImplementation(function (
    this: Element,
    selector: string,
  ) {
    return selector === ":focus-visible" ? false : matches.call(this, selector);
  });
}

const key = (element: HTMLElement, type: "keydown" | "keyup", name: string) =>
  act(async () => {
    element.dispatchEvent(new KeyboardEvent(type, { key: name, bubbles: true, cancelable: true }));
  });

/** Lets a test change `prefers-reduced-motion` while the bar is on screen. */
function liveReducedMotion() {
  let handler: ((value: boolean) => void) | undefined;
  jest.spyOn(AccessibilityInfo, "addEventListener").mockImplementation((event, listener) => {
    if (event === "reduceMotionChanged") handler = listener as (value: boolean) => void;
    return { remove: () => {} } as ReturnType<typeof AccessibilityInfo.addEventListener>;
  });
  return (value: boolean) => act(async () => handler?.(value));
}

const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const motion = () => byTestId("bar-motion") as HTMLElement;
const tab = (name: string) => byTestId(`tab-${name}`) as HTMLElement;
const FULL = "translateY(0px) scale(1)";
const COMPACT = `translateY(${tabBarCompact.lower}px) scale(${tabBarCompact.scale})`;

describe("TabBar compact form on the web", () => {
  it("shrinks and lowers with a CSS transition on the transform", async () => {
    await show(true);
    const style = getComputedStyle(motion());
    expect(style.transform).toBe(COMPACT);
    expect(style.transitionProperty).toBe("transform");
    expect(style.transitionDuration).toBe(`${tabBarMotion.durationMs}ms`);
    expect(style.opacity).toBe("");
  });

  it("is full when not asked to shrink", async () => {
    await show(false);
    expect(getComputedStyle(motion()).transform).toBe(FULL);
  });

  it("puts the tabs in an unscaled layer beside the capsule, which takes no pointer", async () => {
    await show(true);
    const list = byTestId("bar-list") as HTMLElement;
    for (const item of ITEMS) {
      expect(motion().contains(tab(item.key))).toBe(false);
      expect(list.contains(tab(item.key))).toBe(true);
      // The icons scale with the capsule.
      expect(motion().contains(byTestId(`tab-${item.key}-slot`))).toBe(true);
    }
    expect(list.parentElement).toBe(motion().parentElement);
    const layer = getComputedStyle(list);
    expect(layer.transform).toBe("");
    expect(layer.position).toBe("absolute");
    expect(layer.bottom).toBe(`${-tabBarCompact.lower}px`);
    expect(getComputedStyle(motion()).pointerEvents).toBe("none");
    expect(getComputedStyle(list).pointerEvents).toBe("box-none");
    // The icons are drawn for sight only. The tabs carry the names.
    expect(byTestId("bar-icons")?.getAttribute("aria-hidden")).toBe("true");
  });

  it("stays full when the browser prefers reduced motion", async () => {
    prefersReducedMotion(true);
    await show(true);
    expect(getComputedStyle(motion()).transform).toBe(FULL);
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
    expect(getComputedStyle(motion()).transform).toBe(FULL);
  });

  it("stays full while focus moves between tabs, and may shrink once focus leaves", async () => {
    await show(true);
    const outside = document.createElement("button");
    document.body.append(outside);
    await act(async () => tab("home").focus());
    await act(async () => tab("explore").focus());
    expect(getComputedStyle(motion()).transform).toBe(FULL);
    await act(async () => outside.focus());
    // The caller still asks for the compact form in this test.
    expect(getComputedStyle(motion()).transform).toBe(COMPACT);
    outside.remove();
  });

  it("leaves the form to the scroll when a click focuses a tab", async () => {
    const onExpand = await show(true);
    pointerFocus();
    await act(async () => tab("home").focus());
    expect(onExpand).not.toHaveBeenCalled();
    expect(getComputedStyle(motion()).transform).toBe(COMPACT);
  });

  // A click on the selected tab leaves focus on it. The wheel then shrinks
  // the bar, and the next key press must grow it before it acts.
  it("grows first when Space opens a tab that a click focused", async () => {
    await show(false);
    pointerFocus();
    await act(async () => tab("home").focus());
    await act(async () => setCompact(true));
    expect(getComputedStyle(motion()).transform).toBe(COMPACT);
    await key(tab("home"), "keydown", " ");
    expect(calls).toEqual(["expand", "select:home"]);
    expect(getComputedStyle(motion()).transform).toBe(FULL);
  });

  it("grows first, once, when Enter opens a tab that a click focused", async () => {
    await show(false);
    pointerFocus();
    await act(async () => tab("home").focus());
    await act(async () => setCompact(true));
    await key(tab("home"), "keydown", "Enter");
    expect(getComputedStyle(motion()).transform).toBe(FULL);
    await key(tab("home"), "keyup", "Enter");
    expect(calls).toEqual(["expand", "select:home"]);
  });

  it("grows on an arrow key after a click, and stays full while focus is in the tabs", async () => {
    await show(false);
    pointerFocus();
    await act(async () => tab("home").focus());
    await act(async () => setCompact(true));
    await key(tab("home"), "keydown", "ArrowRight");
    expect(calls).toEqual(["expand"]);
    expect(document.activeElement).toBe(tab("explore"));
    expect(getComputedStyle(motion()).transform).toBe(FULL);
  });

  it("jumps to full, with no transition, when reduced motion turns on", async () => {
    const change = liveReducedMotion();
    const onExpand = await show(true);
    expect(getComputedStyle(motion()).transform).toBe(COMPACT);
    await change(true);
    const style = getComputedStyle(motion());
    expect(style.transform).toBe(FULL);
    expect(style.transitionDuration).toBe("0ms");
    expect(onExpand).toHaveBeenCalledTimes(1);
  });

  it("needs a new request to shrink after reduced motion turns off again", async () => {
    const change = liveReducedMotion();
    await show(true);
    await change(true);
    await change(false);
    // The harness keeps asking, so the old request would come back.
    expect(getComputedStyle(motion()).transform).toBe(FULL);
    await act(async () => setCompact(false));
    await act(async () => setCompact(true));
    const style = getComputedStyle(motion());
    expect(style.transform).toBe(COMPACT);
    expect(style.transitionDuration).toBe(`${tabBarMotion.durationMs}ms`);
  });
});
