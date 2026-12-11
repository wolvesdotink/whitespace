import { fireEvent, screen } from "@testing-library/react-native";
import { Platform } from "react-native";
import { TabBar, type TabBarItem } from "../components/TabBar";
import { LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { Icon } from "../icons/Icon";
import { PHONE_METRICS, renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";
import { space, touch } from "../tokens/scale";

const ITEMS: TabBarItem[] = [
  { key: "home", label: "Home", icon: "home" },
  { key: "explore", label: "Explore", icon: "compass" },
  { key: "create", label: "Create", icon: "add", primary: true },
  { key: "messages", label: LONG_NAME, icon: "message" },
  { key: "profile", label: LONG_RTL_NAME, icon: "user" },
];

type Props = { accessibilityState?: { selected?: boolean }; "aria-selected"?: boolean };
const selectedOf = (key: string) => {
  const props = screen.getByTestId(`tab-${key}`).props as Props;
  return props.accessibilityState?.selected ?? props["aria-selected"];
};

const show = (selectedKey = "home", onSelect = jest.fn(), direction: "ltr" | "rtl" = "ltr") =>
  renderWithTheme(
    <TabBar items={ITEMS} selectedKey={selectedKey} onSelect={onSelect} testID="bar" />,
    { direction },
  );

describe("TabBar", () => {
  it("is a tab list of tabs named by their labels", async () => {
    await show();
    // The list itself is not focusable, so screen readers reach each tab.
    expect(screen.getByTestId("bar")).toHaveProp("role", "tablist");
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
    "marks exactly the selected tab as selected on %s",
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
        expect(screen.getByRole("tab", { selected: true })).toBe(screen.getByTestId("tab-explore"));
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
      <TabBar items={ITEMS} selectedKey="home" onSelect={() => {}} bottomInset={0} testID="bar" />,
    );
    expect(screen.getByTestId("bar")).toHaveStyle({ paddingBottom: space.sm });
  });

  it("draws Line icons when idle and Fill icons when selected", async () => {
    const markup = (id: string) =>
      JSON.stringify(screen.getByTestId(id, { includeHiddenElements: true }).children);
    await renderWithTheme(<Icon name="compass" decorative testID="line" />);
    const line = markup("line");
    await renderWithTheme(<Icon name="compass" active decorative testID="fill" />);
    const fill = markup("fill");
    expect(fill).not.toEqual(line);

    await show("home");
    expect(markup("tab-explore-icon")).toEqual(line);
    await show("explore");
    expect(markup("tab-explore-icon")).toEqual(fill);
  });

  it("draws the primary action as a larger round button on the panel colour", async () => {
    await show();
    expect(screen.getByTestId("tab-create-primary", { includeHiddenElements: true })).toHaveStyle({
      backgroundColor: palettes.light.panel,
    });
  });

  it("sits on the frame", async () => {
    await show();
    expect(screen.getByTestId("bar")).toHaveStyle({ backgroundColor: palettes.light.frame });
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
    expect(screen.getByTestId("bar")).toHaveStyle({ flexDirection: "row" });
    expect(screen.getByTestId("bar")).not.toHaveStyle({ flexDirection: "row-reverse" });
  });
});
