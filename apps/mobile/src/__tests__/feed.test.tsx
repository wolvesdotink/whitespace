import { render, screen } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import { MEDIA_ASPECT_RATIOS, palettes, Text, ThemeProvider } from "@whitespace/ui";
import type { ReactElement } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Feed } from "../feed/Feed";
import type { FeedItem } from "../feed/types";

// Fixture content lives only in tests. Every name is made up.
const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
const RTL_NAME = "נועה ברקת";

const ITEMS: FeedItem[] = [
  {
    kind: "photo",
    id: "p1",
    author: { id: "a1", displayName: LONG_NAME },
    createdAt: "2026-12-10T09:00:00Z",
    photo: {
      url: "https://example.invalid/panorama.jpg",
      width: 6000,
      height: 1500,
      dominantColor: "#FBFAF7",
    },
  },
  {
    kind: "text",
    id: "t1",
    author: { id: "a2", displayName: RTL_NAME },
    createdAt: "2026-12-10T08:00:00Z",
    body: "שלום מהחוף.",
  },
  {
    kind: "photo",
    id: "p2",
    author: { id: "a3", displayName: "🌿" },
    createdAt: "2026-12-10T07:00:00Z",
    photo: {
      url: "",
      width: 1179,
      height: 2556,
      dominantColor: "#050505",
      alt: "A dark screenshot",
    },
    caption: "Night mode",
  },
];

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

function renderFeed(ui: ReactElement, scheme: "light" | "dark" = "light") {
  return render(
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale="en" messages={MESSAGES.en}>
        <ThemeProvider scheme={scheme}>{ui}</ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>,
  );
}

const EMPTY = <Text testID="empty">empty</Text>;

describe("Feed", () => {
  it("renders photo and text items in the order given", async () => {
    await renderFeed(<Feed items={ITEMS} empty={EMPTY} label="Feed" />);
    const photos = screen.getAllByRole("img");
    expect(photos.map((p) => (p.props as { "aria-label"?: string })["aria-label"])).toEqual([
      `Photo by ${LONG_NAME}`,
      "A dark screenshot",
    ]);
    expect(screen.getByText("שלום מהחוף.")).toBeOnTheScreen();
    expect(screen.queryByTestId("empty")).toBeNull();
  });

  it("clamps a panorama and a screenshot to the allowed ratios", async () => {
    await renderFeed(<Feed items={ITEMS} empty={EMPTY} label="Feed" />);
    const ratios = screen
      .getAllByRole("img")
      .map(
        (img) =>
          (img.parent?.props as { style?: { aspectRatio?: number } } | undefined)?.style
            ?.aspectRatio,
      );
    expect(ratios).toEqual([MEDIA_ASPECT_RATIOS.landscape, MEDIA_ASPECT_RATIOS.story]);
  });

  it.each(["light", "dark"] as const)("puts author pills on the photos in %s", async (scheme) => {
    await renderFeed(<Feed items={ITEMS} empty={EMPTY} label="Feed" />, scheme);
    // A light photo gets a dark pill and a dark photo a light one.
    expect(screen.getByText(LONG_NAME)).toHaveStyle({ color: palettes[scheme].onScrimDark });
    expect(screen.getByText("Night mode")).toHaveStyle({ color: palettes[scheme].onScrimLight });
  });

  it("shows the empty state when there are no items", async () => {
    await renderFeed(<Feed items={[]} empty={EMPTY} label="Feed" testID="feed" />);
    expect(screen.getByTestId("empty")).toBeOnTheScreen();
  });

  it("is a virtualised list", async () => {
    await renderFeed(<Feed items={ITEMS} empty={EMPTY} label="Feed" testID="feed" />);
    // FlatList renders a VirtualizedList, which passes these props to its scroll view.
    expect(screen.getByTestId("feed")).toHaveProp("data", ITEMS);
  });
});
