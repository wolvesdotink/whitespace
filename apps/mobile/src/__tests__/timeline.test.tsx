// The timeline every page and the home feed share: order, bylines, long
// posts that open in place, and the states around the posts.

import { fireEvent, render, screen } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import { graphemes, palettes, ThemeProvider, touch } from "@whitespace/ui";
import type { ReactElement } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Timeline, type TimelineItem, type TimelineProps } from "../page/Timeline";

// Fixture content lives only in tests. Every name is made up.
const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
const RTL_NAME = "נועה ברקת";

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

function wrap(ui: ReactElement, scheme: "light" | "dark" = "light", locale: "en" | "de" = "en") {
  return (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale={locale} messages={MESSAGES[locale]}>
        <ThemeProvider scheme={scheme}>{ui}</ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
}

const noop = () => {};

function timeline(items: readonly TimelineItem[], props: Partial<TimelineProps> = {}) {
  return (
    <Timeline
      header={<Text>header</Text>}
      items={items}
      rule="Newest first"
      status={{ kind: "ready" }}
      more={{ kind: "end" }}
      empty={{ title: "Nothing yet", body: "Posts show here." }}
      refresh={{ refreshing: false, onRefresh: noop }}
      label="Timeline"
      readMore="Read more"
      showLess="Show less"
      testID="timeline"
      {...props}
    />
  );
}

// 601 graphemes: one more than body type takes, so the card shows an
// excerpt. The last words are past the excerpt.
const BODY = `${"word ".repeat(118)}at the end.`;
type TextItem = Extract<TimelineItem, { kind: "text" }>;
const post = (id: string, text = BODY): TextItem => ({
  id,
  kind: "text",
  text,
  date: "10 Dec 2026",
  byline: { name: RTL_NAME },
});

/** The open ids the list passes to its rows, read from the scroll view. */
const openIds = () =>
  [
    ...(screen.getByTestId("timeline").props as { extraData: ReadonlySet<string> }).extraData,
  ].sort();

describe("Timeline", () => {
  // The list pads its content for the safe area and the tab bar, and a
  // scroll event does not report insets that iOS adds, so the tab bar would
  // misread the list's ends.
  it("turns off the insets iOS would add on its own", async () => {
    await render(wrap(timeline([post("a")])));
    expect(screen.getByTestId("timeline")).toHaveProp("contentInsetAdjustmentBehavior", "never");
  });

  it("is a virtualised list of the items in the order given", async () => {
    const items = [post("b", "Second"), post("a", "First")];
    await render(wrap(timeline(items)));
    expect(screen.getByTestId("timeline")).toHaveProp("data", items);
    const texts = screen
      .getAllByText(/First|Second/)
      .map((node) => (node.props as { children?: unknown }).children);
    expect(texts).toEqual(["Second", "First"]);
  });

  it.each(["light", "dark"] as const)(
    "shows a 60-character author and links to the page in %s",
    async (scheme) => {
      const onPress = jest.fn();
      await render(
        wrap(
          timeline([
            {
              ...post("a", "Hello"),
              byline: {
                name: LONG_NAME,
                handle: "@aurelia",
                open: { label: `Open the page of ${LONG_NAME}`, href: "/u/long", onPress },
              },
            },
          ]),
          scheme,
        ),
      );
      expect(screen.getByText(LONG_NAME)).toHaveStyle({ color: palettes[scheme].onPanel });
      expect(screen.getByText("@aurelia")).toBeOnTheScreen();
      const link = screen.getByRole("link", { name: `Open the page of ${LONG_NAME}` });
      expect(link).toHaveStyle({ minHeight: touch.min });
      await fireEvent.press(link);
      expect(onPress).toHaveBeenCalledTimes(1);
    },
  );

  it("opens the page on a tap on the initials too, without a second link for screen readers", async () => {
    const onPress = jest.fn();
    await render(
      wrap(
        timeline([
          {
            ...post("a", "Hello"),
            byline: {
              name: LONG_NAME,
              open: { label: `Open the page of ${LONG_NAME}`, href: "/u/long", onPress },
            },
          },
        ]),
      ),
    );
    // Hidden from assistive technology, so the default query does not find it.
    expect(screen.queryByTestId("byline-avatar")).toBeNull();
    const avatar = screen.getByTestId("byline-avatar", { includeHiddenElements: true });
    expect(avatar).toHaveProp("accessible", false);
    expect(avatar).toHaveProp("aria-hidden", true);
    await fireEvent.press(avatar);
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(screen.getAllByRole("link")).toHaveLength(1);
  });

  it("shows a byline without a link as plain text", async () => {
    await render(wrap(timeline([post("a", "Hello")])));
    expect(screen.getByText(RTL_NAME)).toBeOnTheScreen();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("shows a notice in a post's place and rows the caller draws", async () => {
    await render(
      wrap(
        timeline([
          { id: "n", kind: "notice", text: "This post could not be checked." },
          { id: "r", kind: "row", row: <Text>a row</Text> },
        ]),
      ),
    );
    expect(screen.getByText("This post could not be checked.")).toBeOnTheScreen();
    expect(screen.getByText("a row")).toBeOnTheScreen();
  });

  it("shows the loading text, the error with its action, and the empty state", async () => {
    const retry = jest.fn();
    const view = await render(
      wrap(timeline([], { status: { kind: "loading", label: "Loading" } })),
    );
    expect(screen.getByText("Loading")).toBeOnTheScreen();

    await view.rerender(
      wrap(
        timeline([], {
          status: {
            kind: "error",
            message: "No connection.",
            retry: { label: "Try again", onPress: retry },
          },
        }),
      ),
    );
    expect(screen.getByText("No connection.")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(retry).toHaveBeenCalledTimes(1);

    const open = jest.fn();
    await view.rerender(
      wrap(
        timeline([], {
          empty: {
            title: "Nothing yet",
            body: "Posts show here.",
            action: { label: "Find", onPress: open },
          },
        }),
      ),
    );
    expect(screen.getByText("Nothing yet")).toBeOnTheScreen();
    await fireEvent.press(screen.getByRole("button", { name: "Find" }));
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("keeps the posts when a refresh fails and says why above them", async () => {
    await render(
      wrap(
        timeline([post("a", "Still here")], {
          status: {
            kind: "error",
            message: "No connection.",
            retry: { label: "Try again", onPress: noop },
          },
        }),
      ),
    );
    expect(screen.getByText("Still here")).toBeOnTheScreen();
    expect(screen.getByText("No connection.")).toBeOnTheScreen();
  });

  it("offers the next page with a button and loads it near the end", async () => {
    const load = jest.fn();
    await render(
      wrap(
        timeline([post("a", "One")], {
          more: { kind: "idle", load: { label: "Load more", onPress: load } },
        }),
      ),
    );
    await fireEvent.press(screen.getByRole("button", { name: "Load more" }));
    await fireEvent(screen.getByTestId("timeline"), "onEndReached");
    expect(load).toHaveBeenCalledTimes(2);
  });

  describe("long text posts", () => {
    it("has a 601-grapheme fixture", () => {
      expect(graphemes(BODY)).toHaveLength(601);
    });

    it("opens the full text in place and closes it again", async () => {
      await render(wrap(timeline([post("long")])));
      expect(screen.queryByText(BODY)).toBeNull();
      const more = screen.getByRole("button", { name: "Read more", expanded: false });
      expect(more).toHaveStyle({ minHeight: touch.min, minWidth: touch.min });
      await fireEvent.press(more);
      expect(screen.getByText(BODY)).toBeOnTheScreen();
      await fireEvent.press(screen.getByRole("button", { name: "Show less", expanded: true }));
      expect(screen.queryByText(BODY)).toBeNull();
    });

    it("shows the longest post the hub takes in full once opened", async () => {
      const longest = "ü".repeat(5000);
      await render(wrap(timeline([post("long", longest)])));
      await fireEvent.press(screen.getByRole("button", { name: "Read more" }));
      expect(screen.getByText(longest)).toBeOnTheScreen();
    });

    it("keeps the open state with the item when rows move", async () => {
      const one = `${BODY} one`;
      const two = `${BODY} two`;
      const view = await render(wrap(timeline([post("first", one), post("second", two)])));
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);
      await view.rerender(wrap(timeline([post("second", two), post("first", one)])));
      expect(screen.getByText(one)).toBeOnTheScreen();
      expect(screen.queryByText(two)).toBeNull();
    });

    it("closes a post that leaves the items and comes back", async () => {
      const one = `${BODY} one`;
      const view = await render(wrap(timeline([post("first", one), post("second")])));
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);
      expect(openIds()).toEqual(["first"]);
      await view.rerender(wrap(timeline([post("second")])));
      expect(openIds()).toEqual([]);
      await view.rerender(wrap(timeline([post("second"), post("first", one)])));
      expect(screen.queryByText(one)).toBeNull();
    });

    it("keeps a post open when a refresh still has it", async () => {
      const one = `${BODY} one`;
      const view = await render(wrap(timeline([post("first", one), post("second")])));
      const [openFirst] = screen.getAllByRole("button", { name: "Read more" });
      if (openFirst === undefined) throw new Error("No button on the first post");
      await fireEvent.press(openFirst);
      await view.rerender(wrap(timeline([post("third"), post("first", one), post("fourth")])));
      expect(screen.getByText(one)).toBeOnTheScreen();
      expect(openIds()).toEqual(["first"]);
    });

    it("offers no button when the excerpt is the whole text", async () => {
      await render(wrap(timeline([post("short", "Short.")])));
      expect(screen.getByText("Short.")).toBeOnTheScreen();
      expect(screen.queryByRole("button", { name: "Read more" })).toBeNull();
    });

    it("labels the button in German when the caller passes German", async () => {
      await render(
        wrap(
          timeline([post("long")], {
            readMore: MESSAGES.de["feed.readMore"],
            showLess: MESSAGES.de["feed.showLess"],
          }),
          "light",
          "de",
        ),
      );
      await fireEvent.press(screen.getByRole("button", { name: MESSAGES.de["feed.readMore"] }));
      expect(
        screen.getByRole("button", { name: MESSAGES.de["feed.showLess"], expanded: true }),
      ).toBeTruthy();
    });
  });
});
