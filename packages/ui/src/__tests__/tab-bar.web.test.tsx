// Runs with react-native-web in a DOM, so focus and keys behave as in a
// browser.

import { act, type ReactNode } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { TabBar, type TabBarItem } from "../components/TabBar";
import { PHONE_METRICS } from "../test-utils";
import { type Direction, ThemeProvider } from "../theme/ThemeProvider";

// The icons are covered by the native tests. Their SVG package needs an asset
// registry that the web preset does not map.
jest.mock("../icons/Icon", () => ({ Icon: () => null }));

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ITEMS: TabBarItem[] = [
  { key: "home", label: "Home", icon: "home" },
  { key: "explore", label: "Explore", icon: "compass" },
  { key: "create", label: "Create", icon: "add", primary: true },
  { key: "messages", label: "Messages", icon: "message" },
  { key: "profile", label: "Profile", icon: "user" },
];

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

async function show(
  selectedKey: string,
  onSelect = jest.fn(),
  direction: Direction = "ltr",
  items: TabBarItem[] = ITEMS,
) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider direction={direction}>
          <TabBar
            items={items}
            selectedKey={selectedKey}
            onSelect={onSelect}
            positionLabel={(item, position, count) => `${item.label}, ${position}/${count}`}
          />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  return onSelect;
}

const tab = (key: string) => {
  const element = document.querySelector<HTMLElement>(`[data-testid="tab-${key}"]`);
  if (element === null) throw new Error(`No tab ${key}`);
  return element;
};

const focused = () => document.activeElement?.getAttribute("data-testid");

async function press(key: string) {
  const target = document.activeElement ?? document.body;
  await act(async () => {
    target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    target.dispatchEvent(new KeyboardEvent("keyup", { key, bubbles: true, cancelable: true }));
  });
}

describe("TabBar on the web", () => {
  it("is a tab list of tabs named by their labels, with the selected one marked", async () => {
    await show("explore");
    expect(document.querySelectorAll('[role="tablist"]')).toHaveLength(1);
    const tabs = Array.from(document.querySelectorAll<HTMLElement>('[role="tab"]'));
    expect(tabs.map((t) => t.getAttribute("aria-label"))).toEqual(ITEMS.map((i) => i.label));
    expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual([
      "false",
      "true",
      "false",
      "false",
      "false",
    ]);
  });

  it("gives a tab the ids the caller passes and leaves them out otherwise", async () => {
    await show("home", jest.fn(), "ltr", [
      { key: "home", label: "Home", icon: "home", tabId: "t-home", panelId: "p-home" },
      { key: "explore", label: "Explore", icon: "compass", tabId: "t-explore" },
      { key: "create", label: "Create", icon: "add" },
    ]);
    expect(tab("home").id).toBe("t-home");
    expect(tab("home").getAttribute("aria-controls")).toBe("p-home");
    expect(tab("explore").id).toBe("t-explore");
    expect(tab("explore").hasAttribute("aria-controls")).toBe(false);
    expect(tab("create").hasAttribute("id")).toBe(false);
    expect(tab("create").hasAttribute("aria-controls")).toBe(false);
  });

  it("puts only the selected tab in the tab order", async () => {
    await show("explore");
    expect(ITEMS.map((item) => tab(item.key).tabIndex)).toEqual([-1, 0, -1, -1, -1]);
  });

  it("moves focus with the arrow keys and wraps around", async () => {
    const onSelect = await show("home");
    await act(async () => tab("home").focus());
    await press("ArrowRight");
    expect(focused()).toBe("tab-explore");
    await press("ArrowLeft");
    await press("ArrowLeft");
    expect(focused()).toBe("tab-profile");
    await press("ArrowRight");
    expect(focused()).toBe("tab-home");
    // Moving focus does not open a tab.
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("swaps the arrow keys in right to left", async () => {
    await show("home", jest.fn(), "rtl");
    await act(async () => tab("home").focus());
    await press("ArrowLeft");
    expect(focused()).toBe("tab-explore");
    await press("ArrowRight");
    expect(focused()).toBe("tab-home");
  });

  // The row takes the theme's direction whatever the document says, and the
  // arrow keys follow the order on screen. jsdom does no layout, so the
  // order on screen comes from the tab list's computed direction.
  describe.each([
    ["rtl", "ltr"],
    ["ltr", "rtl"],
  ] as const)("with the theme in %s under a document in %s", (direction, documentDirection) => {
    beforeEach(() => {
      document.documentElement.dir = documentDirection;
    });
    afterEach(() => {
      document.documentElement.removeAttribute("dir");
    });

    const tabList = () => document.querySelector<HTMLElement>('[role="tablist"]') as HTMLElement;
    /** The tabs from left to right on screen. */
    const leftToRight = () => {
      const tabs = Array.from(tabList().querySelectorAll<HTMLElement>('[role="tab"]'));
      return getComputedStyle(tabList()).direction === "rtl" ? tabs.reverse() : tabs;
    };
    const neighbour = (key: string, side: "left" | "right") => {
      const order = leftToRight();
      const index = order.indexOf(tab(key));
      const next = order[side === "left" ? index - 1 : index + 1];
      return next?.getAttribute("data-testid");
    };

    it("lays out the row in the theme's direction", async () => {
      await show("home", jest.fn(), direction);
      expect(getComputedStyle(tabList()).direction).toBe(direction);
    });

    it("moves focus to the neighbour on screen with each arrow key", async () => {
      await show("explore", jest.fn(), direction);
      await act(async () => tab("explore").focus());
      const left = neighbour("explore", "left");
      await press("ArrowLeft");
      expect(focused()).toBe(left);
      await press("ArrowRight");
      expect(focused()).toBe("tab-explore");
      const right = neighbour("explore", "right");
      await press("ArrowRight");
      expect(focused()).toBe(right);
    });

    it("moves from Home to Explore with the arrow that points at it", async () => {
      await show("home", jest.fn(), direction);
      await act(async () => tab("home").focus());
      const toward = neighbour("home", "left") === "tab-explore" ? "ArrowLeft" : "ArrowRight";
      expect(toward).toBe(direction === "rtl" ? "ArrowLeft" : "ArrowRight");
      await press(toward);
      expect(focused()).toBe("tab-explore");
    });
  });

  it("moves to the first and last tab with Home and End", async () => {
    await show("create");
    await act(async () => tab("create").focus());
    await press("End");
    expect(focused()).toBe("tab-profile");
    await press("Home");
    expect(focused()).toBe("tab-home");
  });

  it.each([
    ["Enter", "Enter"],
    ["Space", " "],
  ])("opens the focused tab with %s", async (_, key) => {
    const onSelect = await show("home");
    await act(async () => tab("home").focus());
    await press("ArrowRight");
    await press("ArrowRight");
    await press(key);
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith("create");
  });

  it("keeps the page from scrolling on Space and the arrow keys", async () => {
    await show("home");
    await act(async () => tab("home").focus());
    for (const key of [" ", "ArrowRight", "End"]) {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      await act(async () => {
        document.activeElement?.dispatchEvent(event);
      });
      expect({ key, prevented: event.defaultPrevented }).toEqual({ key, prevented: true });
    }
  });
});
