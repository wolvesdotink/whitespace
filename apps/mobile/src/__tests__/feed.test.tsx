import { fireEvent, render, screen, within } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import {
  graphemes,
  MEDIA_ASPECT_RATIOS,
  MEDIA_OVERLAY_LINES,
  palettes,
  Text,
  ThemeProvider,
  touch,
} from "@whitespace/ui";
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

function withProviders(
  ui: ReactElement,
  scheme: "light" | "dark" = "light",
  locale: "en" | "de" = "en",
) {
  return (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale={locale} messages={MESSAGES[locale]}>
        <ThemeProvider scheme={scheme}>{ui}</ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
}

function renderFeed(
  ui: ReactElement,
  scheme: "light" | "dark" = "light",
  locale: "en" | "de" = "en",
) {
  return render(withProviders(ui, scheme, locale));
}

const EMPTY = <Text testID="empty">empty</Text>;

describe("Feed", () => {
  // The feed pads its content for the safe area and the tab bar, and a
  // scroll event does not report insets that iOS adds, so the tab bar would
  // misread the list's ends.
  it("turns off the insets iOS would add on its own", async () => {
    await renderFeed(<Feed items={ITEMS} empty={EMPTY} label="Feed" testID="feed" />);
    expect(screen.getByTestId("feed")).toHaveProp("contentInsetAdjustmentBehavior", "never");
  });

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

  it("uses a translated fallback for a blank name and photo description", async () => {
    const photo: FeedItem = {
      kind: "photo",
      id: "blank",
      author: { id: "a", displayName: "  " },
      createdAt: "2026-12-10T09:00:00Z",
      photo: { url: "", width: 1, height: 1, dominantColor: "#808080", alt: " " },
    };
    await renderFeed(<Feed items={[photo]} empty={EMPTY} label="Feed" />, "dark", "de");
    expect(screen.getByText(MESSAGES.de["feed.unnamed"])).toBeOnTheScreen();
    expect(
      screen.getByRole("img", {
        name: MESSAGES.de["feed.photoBy"].replace("{name}", MESSAGES.de["feed.unnamed"]),
      }),
    ).toBeOnTheScreen();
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
    expect(screen.getByText("Night mode")).toHaveStyle({
      textAlign: "center",
      color: palettes[scheme].onPanel,
    });
    // A light photo gets a dark pill and a dark photo a light one.
    expect(screen.getByText(LONG_NAME)).toHaveStyle({ color: palettes[scheme].onScrimDark });
    expect(screen.getByText("🌿")).toHaveStyle({ color: palettes[scheme].onScrimLight });
  });

  it("puts the name in the overlay and the caption below the photo, untruncated", async () => {
    const caption = `${LONG_NAME} `.repeat(8).trim();
    const item: FeedItem = {
      kind: "photo",
      id: "p3",
      author: { id: "a4", displayName: LONG_NAME },
      createdAt: "2026-12-10T06:00:00Z",
      photo: { url: "", width: 1600, height: 900, dominantColor: "#FBFAF7" },
      caption,
    };
    await renderFeed(<Feed items={[item]} empty={EMPTY} label="Feed" />);
    const name = screen.getByText(LONG_NAME);
    expect(name).toHaveProp("numberOfLines", MEDIA_OVERLAY_LINES);
    expect(screen.getByLabelText(LONG_NAME)).toBe(name);
    const text = screen.getByText(caption);
    expect(text).not.toHaveProp("numberOfLines");
    expect(text).toHaveStyle({ color: palettes.light.onPanel });
    // The caption is outside the box with the fixed ratio, so it grows the item.
    const media = screen.getByRole("img").parent;
    expect(media?.props).toHaveProperty("style.aspectRatio", MEDIA_ASPECT_RATIOS.landscape);
    expect(within(media as NonNullable<typeof media>).queryByText(caption)).toBeNull();
  });

  describe("long text posts", () => {
    // 601 graphemes and no title: one more than body type takes, so the card
    // shows an excerpt. The last words are past the excerpt.
    const body = `${"word ".repeat(118)}at the end.`;
    const post = (id: string, text = body): FeedItem => ({
      kind: "text",
      id,
      author: { id: `author-${id}`, displayName: RTL_NAME },
      createdAt: "2026-12-10T05:00:00Z",
      body: text,
    });

    it("has a 601-grapheme fixture", () => {
      expect(graphemes(body)).toHaveLength(601);
    });

    it("opens the full text in place and closes it again", async () => {
      await renderFeed(<Feed items={[post("long")]} empty={EMPTY} label="Feed" />);
      expect(screen.queryByText(body)).toBeNull();
      const more = screen.getByRole("button", { name: "Read more", expanded: false });
      expect(more).toHaveStyle({ minHeight: touch.min, minWidth: touch.min });

      await fireEvent.press(more);
      expect(screen.getByText(body)).toBeOnTheScreen();
      const less = screen.getByRole("button", { name: "Show less", expanded: true });

      await fireEvent.press(less);
      expect(screen.queryByText(body)).toBeNull();
      expect(screen.getByRole("button", { name: "Read more", expanded: false })).toBeTruthy();
    });

    it("labels the button in German", async () => {
      await renderFeed(<Feed items={[post("long")]} empty={EMPTY} label="Feed" />, "light", "de");
      await fireEvent.press(screen.getByRole("button", { name: "Weiterlesen" }));
      expect(screen.getByRole("button", { name: "Weniger anzeigen", expanded: true })).toBeTruthy();
    });

    it("keeps the open state with the item when rows move", async () => {
      const one = `${body} one`;
      const two = `${body} two`;
      const first = post("first", one);
      const second = post("second", two);
      const feed = (items: FeedItem[]) =>
        withProviders(<Feed items={items} empty={EMPTY} label="Feed" />);
      const view = await renderFeed(<Feed items={[first, second]} empty={EMPTY} label="Feed" />);
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);
      expect(screen.getByText(one)).toBeOnTheScreen();

      // The list reuses rows by position. The state follows the id.
      await view.rerender(feed([second, first]));
      expect(screen.getByText(one)).toBeOnTheScreen();
      expect(screen.queryByText(two)).toBeNull();
    });

    /** The open ids the list passes to its rows, read from the scroll view. */
    const openIds = () =>
      [
        ...(screen.getByTestId("feed").props as { extraData: ReadonlySet<string> }).extraData,
      ].sort();

    it("closes a post that leaves the data and comes back", async () => {
      const one = `${body} one`;
      const first = post("first", one);
      const second = post("second");
      const feed = (items: FeedItem[]) =>
        withProviders(<Feed items={items} empty={EMPTY} label="Feed" testID="feed" />);
      const view = await renderFeed(
        <Feed items={[first, second]} empty={EMPTY} label="Feed" testID="feed" />,
      );
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);
      expect(screen.getByText(one)).toBeOnTheScreen();
      expect(openIds()).toEqual(["first"]);

      await view.rerender(feed([second]));
      expect(openIds()).toEqual([]);
      await view.rerender(feed([second, first]));
      expect(screen.queryByText(one)).toBeNull();
      expect(openIds()).toEqual([]);
      expect(screen.getAllByRole("button", { name: "Read more", expanded: false })).toHaveLength(2);
    });

    it("keeps a post open when new data still has it", async () => {
      const one = `${body} one`;
      const feed = (items: FeedItem[]) =>
        withProviders(<Feed items={items} empty={EMPTY} label="Feed" testID="feed" />);
      const view = await renderFeed(
        <Feed
          items={[post("first", one), post("second")]}
          empty={EMPTY}
          label="Feed"
          testID="feed"
        />,
      );
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);

      // New objects with the same id, as a refetch returns them, and a new
      // post above.
      await view.rerender(feed([post("third"), post("first", one), post("fourth")]));
      expect(screen.getByText(one)).toBeOnTheScreen();
      expect(screen.getByRole("button", { name: "Show less", expanded: true })).toBeTruthy();
      expect(openIds()).toEqual(["first"]);
    });

    it("holds no id that is not in the data", async () => {
      const ids = ["a", "b", "c", "d", "e"];
      const feed = (items: FeedItem[]) =>
        withProviders(<Feed items={items} empty={EMPTY} label="Feed" testID="feed" />);
      const view = await renderFeed(
        <Feed items={ids.map((id) => post(id))} empty={EMPTY} label="Feed" testID="feed" />,
      );
      for (const button of screen.getAllByRole("button", { name: "Read more" })) {
        await fireEvent.press(button);
      }
      expect(openIds()).toEqual(ids);

      // Each data set replaces the last, as paging through new feeds would.
      for (const shown of [["b", "c", "x"], ["c", "y"], ["z"], [], ["a", "c"]]) {
        await view.rerender(feed(shown.map((id) => post(id))));
        expect({ shown, open: openIds() }).toEqual({
          shown,
          open: openIds().filter((id) => shown.includes(id)),
        });
      }
      expect(openIds()).toEqual([]);
    });

    it("offers no button when the excerpt is the whole text", async () => {
      await renderFeed(
        <Feed
          items={[{ ...post("short"), title: "A title", body: "Short." } as FeedItem]}
          empty={EMPTY}
          label="Feed"
        />,
      );
      expect(screen.getByText("Short.")).toBeOnTheScreen();
      expect(screen.queryByRole("button", { name: "Read more" })).toBeNull();
    });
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
