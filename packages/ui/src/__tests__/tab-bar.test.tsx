import { fireEvent, screen } from "@testing-library/react-native";
import { Platform } from "react-native";
import { TAB_BAR_MIN_CLEARANCE, TabBar, type TabBarItem } from "../components/TabBar";
import { LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { Icon } from "../icons/Icon";
import { PHONE_METRICS, renderWithTheme } from "../test-utils";
import { SurfaceProvider } from "../theme/surface";
import { palettes } from "../tokens/colors";
import { space, touch } from "../tokens/scale";

const ITEMS: TabBarItem[] = [
  { key: "home", label: "Home", icon: "home" },
  { key: "explore", label: "Explore", icon: "compass" },
  { key: "create", label: "Create", icon: "create" },
  { key: "messages", label: LONG_NAME, icon: "message" },
  { key: "profile", label: LONG_RTL_NAME, icon: "user" },
];

type Props = { accessibilityState?: { selected?: boolean }; "aria-selected"?: boolean };
const selectedOf = (key: string) => {
  const props = screen.getByTestId(`tab-${key}`).props as Props;
  return props.accessibilityState?.selected ?? props["aria-selected"];
};

// The caller translates this. The tests use a format no locale has, so they
// show that the bar passes it through unchanged.
const positionLabel = (item: TabBarItem, position: number, count: number) =>
  `${item.label} (tab ${position}/${count})`;

const show = (selectedKey = "home", onSelect = jest.fn(), direction: "ltr" | "rtl" = "ltr") =>
  renderWithTheme(
    <TabBar
      items={ITEMS}
      selectedKey={selectedKey}
      onSelect={onSelect}
      positionLabel={positionLabel}
      testID="bar"
    />,
    { direction },
  );

const styleOf = (id: string) => {
  const { style } = screen.getByTestId(id, { includeHiddenElements: true }).props as {
    style?: unknown;
  };
  return Object.assign({}, ...[style].flat()) as { backgroundColor?: unknown };
};

const roleOf = (key: string) => (screen.getByTestId(`tab-${key}`).props as { role?: string }).role;
const labelOf = (key: string) => {
  // Pressable passes aria-label on as accessibilityLabel.
  const props = screen.getByTestId(`tab-${key}`).props as {
    accessibilityLabel?: string;
    "aria-label"?: string;
  };
  return props.accessibilityLabel ?? props["aria-label"];
};

describe("TabBar roles on each platform", () => {
  // React Native maps the tab role to no trait on iOS (RCTViewManager.m), so
  // VoiceOver would not say the item can be pressed. Android describes it as a
  // tab (ReactAccessibilityDelegate.kt). React Navigation's bar does the same.
  it("is a selected button named with its position on iOS", async () => {
    const platform = jest.replaceProperty(Platform, "OS", "ios");
    try {
      await show("explore");
      expect(ITEMS.map((item) => roleOf(item.key))).toEqual(Array(5).fill("button"));
      expect(ITEMS.map((item) => labelOf(item.key))).toEqual(
        ITEMS.map((item, i) => positionLabel(item, i + 1, ITEMS.length)),
      );
      expect(screen.getByRole("button", { selected: true })).toBe(
        screen.getByTestId("tab-explore"),
      );
      // The bar does not handle keys on iOS. The system moves focus.
      expect(screen.getByTestId("tab-home")).not.toHaveProp("onKeyDown");
    } finally {
      platform.restore();
    }
  });

  it.each(["android", "web"] as const)("is a selected tab named by its label on %s", async (os) => {
    const platform = jest.replaceProperty(Platform, "OS", os);
    try {
      await show("explore");
      expect(ITEMS.map((item) => roleOf(item.key))).toEqual(Array(5).fill("tab"));
      expect(ITEMS.map((item) => labelOf(item.key))).toEqual(ITEMS.map((item) => item.label));
      expect(screen.getByRole("tab", { selected: true })).toBe(screen.getByTestId("tab-explore"));
    } finally {
      platform.restore();
    }
  });

  it("handles keys and roving focus only on the web", async () => {
    const platform = jest.replaceProperty(Platform, "OS", "android");
    try {
      await show("explore");
      expect(screen.getByTestId("tab-home")).not.toHaveProp("onKeyDown");
      expect(screen.getByTestId("tab-home")).not.toHaveProp("tabIndex");
    } finally {
      platform.restore();
    }
  });

  it.each(["ios", "android"] as const)("ignores the tab and panel ids on %s", async (os) => {
    const platform = jest.replaceProperty(Platform, "OS", os);
    try {
      await renderWithTheme(
        <TabBar
          items={ITEMS.map((item) => ({
            ...item,
            tabId: `t-${item.key}`,
            panelId: `p-${item.key}`,
          }))}
          selectedKey="home"
          onSelect={jest.fn()}
          positionLabel={positionLabel}
        />,
      );
      for (const prop of ["id", "nativeID", "aria-controls", "accessibilityControls"]) {
        expect(screen.getByTestId("tab-home")).not.toHaveProp(prop);
      }
    } finally {
      platform.restore();
    }
  });
});

// The tests below read the tab role, which the bar sets on Android and the web.
describe("TabBar", () => {
  let platform: { restore: () => void } | undefined;
  beforeEach(() => {
    platform = jest.replaceProperty(Platform, "OS", "android");
  });
  afterEach(() => platform?.restore());

  it("is a tab list of tabs named by their labels", async () => {
    await show();
    // The list itself is not focusable, so screen readers reach each tab.
    expect(screen.getByTestId("bar-list")).toHaveProp("role", "tablist");
    expect(screen.getAllByRole("tab")).toHaveLength(5);
    for (const item of ITEMS) {
      expect(screen.getByRole("tab", { name: item.label })).toBeOnTheScreen();
    }
  });

  it("hides the icons from screen readers, so each name is read once", async () => {
    await show();
    expect(screen.queryByRole("img")).toBeNull();
  });

  it.each(["ios", "android", "web"] as const)(
    "marks exactly the selected item as selected on %s",
    async (os) => {
      const platform = jest.replaceProperty(Platform, "OS", os);
      try {
        await show("explore");
        expect(ITEMS.map((item) => selectedOf(item.key))).toEqual([
          false,
          true,
          false,
          false,
          false,
        ]);
      } finally {
        platform.restore();
      }
    },
  );

  it("calls back with the key of the pressed tab", async () => {
    const onSelect = jest.fn();
    await show("home", onSelect);
    await fireEvent.press(screen.getByRole("tab", { name: "Create" }));
    expect(onSelect).toHaveBeenCalledWith("create");
  });

  it("gives every tab a target of at least 44 by 44 pt", async () => {
    await show();
    for (const tab of screen.getAllByRole("tab")) {
      expect(tab).toHaveStyle({ minWidth: touch.min, minHeight: touch.min });
    }
  });

  it("keeps clear of the home indicator", async () => {
    await show();
    expect(screen.getByTestId("bar")).toHaveStyle({
      paddingBottom: PHONE_METRICS.insets.bottom + space.sm,
    });
  });

  it("takes the inset from the navigator when it passes one", async () => {
    await renderWithTheme(
      <TabBar
        items={ITEMS}
        selectedKey="home"
        onSelect={() => {}}
        positionLabel={positionLabel}
        bottomInset={0}
        testID="bar"
      />,
    );
    expect(screen.getByTestId("bar")).toHaveStyle({ paddingBottom: space.sm });
  });

  it("draws Line icons when idle and Fill icons when selected", async () => {
    const markup = (id: string) =>
      JSON.stringify(screen.getByTestId(id, { includeHiddenElements: true }).children);
    // The tabs sit on the glass, which is the panel surface.
    const onPanel = (active: boolean, testID: string) => (
      <SurfaceProvider surface="panel">
        <Icon name="compass" active={active} decorative testID={testID} />
      </SurfaceProvider>
    );
    await renderWithTheme(onPanel(false, "line"));
    const line = markup("line");
    await renderWithTheme(onPanel(true, "fill"));
    const fill = markup("fill");
    expect(fill).not.toEqual(line);

    await show("home");
    expect(markup("tab-explore-icon")).toEqual(line);
    await show("explore");
    expect(markup("tab-explore-icon")).toEqual(fill);
  });

  it("draws the create action like every other tab, with no shape of its own", async () => {
    await show();
    expect(screen.queryByTestId("tab-create-primary", { includeHiddenElements: true })).toBeNull();
    const slots = ITEMS.map((item) => styleOf(`tab-${item.key}-slot`));
    for (const style of slots) expect(style).toEqual(slots[0]);
    // The targets differ only in how they share the width: see tabHitFlex.
    const targets = ITEMS.map((item) => {
      const {
        flexGrow: _grow,
        flexBasis: _basis,
        ...rest
      } = styleOf(`tab-${item.key}`) as object & {
        flexGrow?: unknown;
        flexBasis?: unknown;
      };
      return rest;
    });
    for (const style of targets) expect(style).toEqual(targets[0]);
  });

  // One surface: the bar is a Glass capsule holding the tabs directly. The
  // selected tab has no shape behind it, and no tab has one until pressed.
  it("marks the selected tab only by its icon, with no shape behind it", async () => {
    await show("explore");
    for (const item of ITEMS) {
      expect(styleOf(`tab-${item.key}`).backgroundColor).toBeUndefined();
      expect(styleOf(`tab-${item.key}-slot`).backgroundColor).toBeUndefined();
    }
  });

  it("puts the tabs straight on one capsule, which floats over the content", async () => {
    await show();
    const bar = screen.getByTestId("bar");
    expect(bar).toHaveStyle({ position: "absolute", bottom: 0 });
    expect(bar).not.toHaveStyle({ backgroundColor: expect.anything() });
    expect(screen.getByTestId("bar-capsule")).toHaveStyle({
      borderRadius: 999,
      backgroundColor: palettes.light.panel,
    });
    expect(screen.getByTestId("bar-list")).not.toHaveStyle({
      backgroundColor: expect.anything(),
    });
  });

  it("reports the height it covers, so screens can keep clear of it", async () => {
    const onHeightChange = jest.fn();
    await renderWithTheme(
      <TabBar
        items={ITEMS}
        selectedKey="home"
        onSelect={() => {}}
        positionLabel={positionLabel}
        onHeightChange={onHeightChange}
        testID="bar"
      />,
    );
    await fireEvent(screen.getByTestId("bar"), "layout", {
      nativeEvent: { layout: { x: 0, y: 0, width: 360, height: 102 } },
    });
    expect(onHeightChange).toHaveBeenCalledWith(102);
  });

  // Screens pad their end by this minimum before the bar measures itself, so
  // it must add up to the bar's real layout: the gap under the capsule, the
  // capsule's padding and edge on both sides, and one tab.
  it("covers at least TAB_BAR_MIN_CLEARANCE above the bottom inset", async () => {
    const bottomInset = 34;
    await renderWithTheme(
      <TabBar
        items={ITEMS}
        selectedKey="home"
        onSelect={() => {}}
        positionLabel={positionLabel}
        bottomInset={bottomInset}
        testID="bar"
      />,
    );
    type Box = {
      paddingBottom?: number;
      padding?: number;
      borderWidth?: number;
      minHeight?: number;
    };
    const flat = (id: string) => styleOf(id) as Box;
    const gap = (flat("bar").paddingBottom ?? 0) - bottomInset;
    const capsule = flat("bar-capsule");
    const tabHeight = flat("tab-home-slot").minHeight ?? 0;
    expect(gap).toBeGreaterThan(0);
    expect(tabHeight).toBe(touch.min);
    expect(gap + 2 * (capsule.padding ?? 0) + 2 * (capsule.borderWidth ?? 0) + tabHeight).toBe(
      TAB_BAR_MIN_CLEARANCE,
    );
  });

  // React Native mirrors a row in right to left. The bar must keep the items
  // in reading order and leave the mirroring to the platform, so Home ends up
  // on the right in Arabic or Hebrew.
  it("keeps reading order and lets the platform mirror it in right to left", async () => {
    await show("home", jest.fn(), "rtl");
    const order = screen
      .getAllByRole("tab")
      .map((tab) => (tab.props as { testID?: string }).testID);
    expect(order).toEqual(ITEMS.map((item) => `tab-${item.key}`));
    expect(screen.getByTestId("bar-list")).toHaveStyle({ flexDirection: "row" });
    expect(screen.getByTestId("bar-list")).not.toHaveStyle({ flexDirection: "row-reverse" });
    // The row sets no direction of its own, so I18nManager mirrors it.
    const style = (screen.getByTestId("bar-list").props as { style?: object }).style;
    expect(style).not.toHaveProperty("direction");
  });
});
