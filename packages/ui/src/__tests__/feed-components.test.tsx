import { fireEvent, screen, within } from "@testing-library/react-native";
import { Text as NativeText } from "react-native";
import { Avatar } from "../components/Avatar";
import { EmptyState } from "../components/EmptyState";
import { MediaCard } from "../components/MediaCard";
import { Pill } from "../components/Pill";
import { Screen } from "../components/Screen";
import { StoryRing } from "../components/StoryRing";
import { StoryRow, type StoryRowItem } from "../components/StoryRow";
import { Text } from "../components/Text";
import { TextCard, textPostLayout } from "../components/TextCard";
import {
  EMOJI_NAME,
  HEBREW_NAME,
  LONG_NAME,
  LONG_RTL_NAME,
  PANORAMA,
  SCREENSHOT,
  VERY_DARK,
  VERY_LIGHT,
} from "../fixtures";
import { overlayFor } from "../overlay";
import { findClippingRisks, renderWithTheme, SETUPS } from "../test-utils";
import { palettes } from "../tokens/colors";
import {
  MEDIA_ASPECT_RATIOS,
  MEDIA_FALLBACK_COLOR,
  MEDIA_OVERLAY_LINES,
  TEXT_POST_LAYOUT,
} from "../tokens/media";
import { avatarSize, borderWidth, layout, radius, space, storyRing, touch } from "../tokens/scale";
import { typeScale } from "../tokens/typography";

const IMAGE = "https://example.invalid/photo.jpg";

type HostNode = {
  type: string;
  props: { style?: unknown; [prop: string]: unknown };
  children: (HostNode | string)[];
};

/** Finds host nodes of a type under a node, depth first. */
function findAll(node: HostNode | string, type: string): HostNode[] {
  if (typeof node === "string") return [];
  const here = node.type === type ? [node] : [];
  return [...here, ...node.children.flatMap((child) => findAll(child, type))];
}

const byID = (id: string) =>
  screen.getByTestId(id, { includeHiddenElements: true }) as unknown as HostNode;

describe("Avatar", () => {
  it("shows the image when there is one", async () => {
    await renderWithTheme(<Avatar name="Mira Tolvane" uri={IMAGE} testID="avatar" />);
    expect(byID("avatar-image")).toBeTruthy();
    expect(screen.queryByTestId("avatar-initials", { includeHiddenElements: true })).toBeNull();
  });

  it("falls back to initials when the image fails to load", async () => {
    await renderWithTheme(<Avatar name="Mira Tolvane" uri={IMAGE} testID="avatar" />);
    await fireEvent(screen.getByTestId("avatar-image", { includeHiddenElements: true }), "error", {
      nativeEvent: { error: "404" },
    });
    expect(screen.queryByTestId("avatar-image", { includeHiddenElements: true })).toBeNull();
    expect(JSON.stringify(byID("avatar-initials"))).toContain('"MT"');
  });

  it.each([
    ["a missing avatar", "Mira Tolvane", "MT"],
    ["an empty image address", "Quorra", "Q"],
    ["a 60-character name", LONG_NAME, "AH"],
    ["an Arabic name", LONG_RTL_NAME, "عن"],
    ["a Hebrew name", HEBREW_NAME, "נב"],
    ["an emoji-only name", EMOJI_NAME, "🌿"],
  ])("draws initials for %s", async (_, name, initials) => {
    await renderWithTheme(<Avatar name={name} uri="" testID="avatar" />, { direction: "rtl" });
    expect(JSON.stringify(byID("avatar-initials"))).toContain(JSON.stringify(initials));
  });

  it("shows a person icon for an empty name", async () => {
    await renderWithTheme(<Avatar name="" testID="avatar" />);
    expect(screen.queryByTestId("avatar-initials", { includeHiddenElements: true })).toBeNull();
    expect(findAll(byID("avatar"), "RNSVGSvgView").length).toBeGreaterThan(0);
  });

  it.each(Object.entries(avatarSize))("is %s at %d pt", async (size, points) => {
    await renderWithTheme(
      <Avatar name="Mira Tolvane" size={size as keyof typeof avatarSize} testID="avatar" />,
    );
    expect(byID("avatar")).toHaveStyle({ width: points, height: points });
  });

  it("is hidden from screen readers unless it has a label", async () => {
    await renderWithTheme(<Avatar name="Mira Tolvane" />);
    expect(screen.queryByRole("img")).toBeNull();
    await renderWithTheme(<Avatar name="Mira Tolvane" label="Mira Tolvane" />);
    expect(screen.getByRole("img", { name: "Mira Tolvane" })).toBeOnTheScreen();
  });
});

describe("StoryRing", () => {
  const ring = (state: "unopened" | "opened" | "none") =>
    renderWithTheme(
      <StoryRing name="Mira" state={state} label="Mira" onPress={() => {}} testID="story" />,
    );

  it("shows opened and unopened state by ring thickness, not colour alone", async () => {
    await ring("unopened");
    const unopened = byID("story-ring");
    expect(unopened).toHaveStyle({ borderWidth: storyRing.unopened });
    await ring("opened");
    expect(byID("story-ring")).toHaveStyle({ borderWidth: storyRing.opened });
    expect(storyRing.unopened).toBeGreaterThanOrEqual(storyRing.opened * 2);
  });

  it("keeps the same outer size in every state", async () => {
    const sizes: number[] = [];
    for (const state of ["unopened", "opened", "none"] as const) {
      await ring(state);
      const style = byID("story-ring").props.style as { borderWidth: number; padding: number };
      sizes.push(style.borderWidth + style.padding);
    }
    expect(new Set(sizes).size).toBe(1);
  });

  it("truncates a 60-character name to one line and gives screen readers all of it", async () => {
    await renderWithTheme(
      <StoryRing
        name={LONG_NAME}
        state="unopened"
        label={`${LONG_NAME}, new story`}
        onPress={() => {}}
      />,
    );
    const button = screen.getByRole("button", { name: `${LONG_NAME}, new story` });
    expect(button).toHaveStyle({ width: storyRing.itemWidth, minHeight: touch.min });
    const name = screen.getByText(LONG_NAME, { includeHiddenElements: true });
    expect(name).toHaveProp("numberOfLines", 1);
    expect(name).not.toHaveProp("allowFontScaling", false);
  });

  it("shows your story without a photo as the add icon itself, with no badge", async () => {
    await renderWithTheme(
      <StoryRing name="You" state="none" label="Add" onPress={() => {}} add testID="story" />,
    );
    expect(screen.queryByTestId("story-badge", { includeHiddenElements: true })).toBeNull();
    expect(byID("story-thumbnail")).toHaveStyle({
      width: avatarSize.story,
      borderRadius: radius.thumbnail,
    });
  });

  it("puts a small add badge on your story when it shows your photo", async () => {
    await renderWithTheme(
      <StoryRing
        name="You"
        uri={IMAGE}
        state="none"
        label="Add"
        onPress={() => {}}
        add
        testID="story"
      />,
    );
    expect(byID("story-badge")).toHaveStyle({ width: storyRing.badge });
  });
});

describe("StoryRow", () => {
  const items: StoryRowItem[] = [
    { key: "c", name: LONG_NAME, opened: false, label: "c" },
    { key: "a", name: LONG_RTL_NAME, opened: true, label: "a" },
    { key: "b", name: EMOJI_NAME, opened: false, label: "b", uri: IMAGE },
    { key: "d", name: "", opened: true, label: "d" },
  ];

  it("keeps the order it is given, with your story first", async () => {
    const onOpen = jest.fn();
    const onOwn = jest.fn();
    await renderWithTheme(
      <StoryRow
        items={items}
        onOpen={onOpen}
        label="Stories"
        own={{ name: "You", state: "none", label: "own", onPress: onOwn }}
      />,
      { direction: "rtl" },
    );
    const labels = screen
      .getAllByRole("button")
      .map((b) => (b.props as { accessibilityLabel?: string }).accessibilityLabel);
    expect(labels).toEqual(["own", "c", "a", "b", "d"]);
    await fireEvent.press(screen.getByRole("button", { name: "a" }));
    expect(onOpen).toHaveBeenCalledWith("a");
    await fireEvent.press(screen.getByRole("button", { name: "own" }));
    expect(onOwn).toHaveBeenCalledTimes(1);
  });

  it("draws every preview as a rounded square of one size", async () => {
    await renderWithTheme(
      <StoryRow
        items={items}
        onOpen={() => {}}
        label="Stories"
        own={{ name: "You", state: "none", label: "own", onPress: () => {} }}
      />,
    );
    for (const id of ["story-own", "story-a", "story-b", "story-c", "story-d"]) {
      expect(byID(`${id}-thumbnail`)).toHaveStyle({
        width: avatarSize.story,
        borderRadius: radius.thumbnail,
      });
    }
  });

  it("scrolls sideways and is named for screen readers", async () => {
    await renderWithTheme(
      <StoryRow items={items} onOpen={() => {}} label="Stories" testID="row" />,
    );
    const row = screen.getByTestId("row");
    expect(row).toHaveProp("horizontal", true);
    expect(row).toHaveProp("aria-label", "Stories");
  });

  it("renders nothing but your story when nobody has one", async () => {
    await renderWithTheme(
      <StoryRow
        items={[]}
        onOpen={() => {}}
        label="Stories"
        own={{ name: "", state: "none", label: "own", onPress: () => {} }}
      />,
    );
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it('does not take initials from the words "Your story"', async () => {
    await renderWithTheme(
      <StoryRow
        items={[]}
        onOpen={() => {}}
        label="Stories"
        own={{ name: "Your story", state: "none", label: "own", onPress: () => {} }}
      />,
    );
    expect(JSON.stringify(screen.toJSON())).not.toContain('"YS"');
    expect(screen.getByText("Your story", { includeHiddenElements: true })).toBeTruthy();
  });

  it("shows your photo with an add badge, and no initials if it fails to load", async () => {
    await renderWithTheme(
      <StoryRow
        items={[]}
        onOpen={() => {}}
        label="Stories"
        own={{ name: "Your story", uri: IMAGE, state: "none", label: "own", onPress: () => {} }}
      />,
    );
    expect(byID("story-own-badge")).toBeTruthy();
    expect(JSON.stringify(screen.toJSON())).not.toContain('"YS"');
  });
});

describe("MediaCard", () => {
  it.each([
    ["a panorama", PANORAMA, MEDIA_ASPECT_RATIOS.landscape],
    ["a tall screenshot", SCREENSHOT, MEDIA_ASPECT_RATIOS.story],
    ["a 4:5 photo", 0.8, MEDIA_ASPECT_RATIOS.portrait],
    ["a square photo", 1, MEDIA_ASPECT_RATIOS.square],
  ])("clamps %s to an allowed ratio", async (_, ratio, expected) => {
    await renderWithTheme(
      <MediaCard
        aspectRatio={ratio}
        dominantColor={VERY_DARK}
        label="A photo"
        uri={IMAGE}
        testID="card"
      />,
    );
    expect(screen.getByTestId("card")).toHaveStyle({
      padding: space.sm,
      borderRadius: radius.panel,
    });
    expect(screen.getByTestId("card-media")).toHaveStyle({ aspectRatio: expected });
  });

  it("fills with the dominant colour while the image loads, and without one", async () => {
    await renderWithTheme(
      <MediaCard aspectRatio={1} dominantColor="#7A4E2D" label="A photo" testID="card" />,
    );
    expect(screen.getByRole("img", { name: "A photo" })).toHaveStyle({
      backgroundColor: "#7A4E2D",
    });
  });

  it.each(["rgba(9999, 0, 0, 1)", "red", "#FFF", ""])(
    "renders a malformed dominant colour %j as the fallback colour",
    async (bad) => {
      await renderWithTheme(
        <MediaCard
          aspectRatio={1}
          dominantColor={bad}
          label="A photo"
          top={(overlay) => <Pill scrim={overlay.scrim}>{LONG_NAME}</Pill>}
          testID="card"
        />,
      );
      expect(screen.getByRole("img", { name: "A photo" })).toHaveStyle({
        backgroundColor: MEDIA_FALLBACK_COLOR,
      });
    },
  );

  it.each([
    ["a very light photo", VERY_LIGHT, "dark"],
    ["a very dark photo", VERY_DARK, "light"],
  ] as const)("puts readable pills on %s", async (_, color, scrim) => {
    await renderWithTheme(
      <MediaCard
        aspectRatio={PANORAMA}
        dominantColor={color}
        label="A photo"
        top={(overlay) => (
          <Pill scrim={overlay.scrim} testID="pill">
            {LONG_RTL_NAME}
          </Pill>
        )}
        bottom={(overlay) => <NativeText testID="bottom">{overlay.tone}</NativeText>}
        testID="card"
      />,
      { direction: "rtl" },
    );
    const expected = overlayFor({ dominantColor: color });
    expect(expected.scrim).toBe(scrim);
    expect(screen.getByTestId("pill")).toHaveStyle({
      backgroundColor: scrim === "dark" ? palettes.light.scrimDark : palettes.light.scrimLight,
    });
    expect(screen.getByText(LONG_RTL_NAME)).toHaveStyle({ color: expected.textColor });
    expect(screen.getByTestId("bottom")).toHaveTextContent(expected.tone);
  });

  describe("overlays on a 16:9 card on a 360 pt screen", () => {
    // The worst case: a landscape card is the shortest, and a 60-character
    // name in both overlays at twice the default text size.
    const FONT_SCALE = 2;
    const cardHeight =
      (layout.baseWidth - 2 * (layout.gutter + space.sm)) / MEDIA_ASPECT_RATIOS.landscape;

    const showWorstCase = async (caption?: string) => {
      const rn = jest.requireActual("react-native") as typeof import("react-native");
      jest
        .spyOn(rn, "useWindowDimensions")
        .mockReturnValue({ width: 360, height: 780, scale: 3, fontScale: FONT_SCALE });
      jest.spyOn(rn.PixelRatio, "getFontScale").mockReturnValue(FONT_SCALE);
      try {
        await renderWithTheme(
          <MediaCard
            aspectRatio={16 / 9}
            dominantColor={VERY_LIGHT}
            label="A photo"
            top={(o) => (
              <Pill scrim={o.scrim} testID="top-pill">
                {LONG_NAME}
              </Pill>
            )}
            bottom={(o) => (
              <Pill scrim={o.scrim} icon="lock" testID="bottom-pill">
                {LONG_RTL_NAME}
              </Pill>
            )}
            {...(caption !== undefined && { caption: <Text testID="caption">{caption}</Text> })}
            testID="card"
          />,
        );
      } finally {
        jest.restoreAllMocks();
      }
    };

    it("fits a one-line pill at each edge in the card, at twice the text size", () => {
      // Jest does not lay out, so this adds up the heights from the tokens.
      // A pill is its text lines plus its padding, and an edge adds its own.
      const pill =
        typeScale.label.lineHeight * FONT_SCALE * MEDIA_OVERLAY_LINES +
        2 * (space.xs + borderWidth.thin);
      const edge = pill + 2 * space.md;
      expect(cardHeight).toBeCloseTo(184.5, 1);
      expect(edge).toBeLessThanOrEqual(cardHeight / 2);
      expect(MEDIA_OVERLAY_LINES).toBeGreaterThanOrEqual(1);
      expect(MEDIA_OVERLAY_LINES).toBeLessThanOrEqual(2);
    });

    it("gives each edge one row and at most half the card", async () => {
      await showWorstCase();
      for (const id of ["card-top", "card-bottom"]) {
        expect(screen.getByTestId(id)).toHaveStyle({
          position: "absolute",
          maxHeight: "50%",
          overflow: "hidden",
          flexDirection: "row",
          flexWrap: "nowrap",
        });
      }
      expect(screen.getByTestId("card-top")).toHaveStyle({ top: 0 });
      expect(screen.getByTestId("card-bottom")).toHaveStyle({ bottom: 0 });
    });

    it("truncates pill text and keeps the full text for screen readers", async () => {
      await showWorstCase();
      for (const name of [LONG_NAME, LONG_RTL_NAME]) {
        const text = screen.getByText(name);
        expect(text).toHaveProp("numberOfLines", MEDIA_OVERLAY_LINES);
        expect(text).toHaveProp("aria-label", name);
        expect(screen.getByLabelText(name)).toBe(text);
      }
      // The pills may shrink to the width of the edge, so the text truncates
      // instead of pushing the second pill out of the card.
      expect(screen.getByTestId("top-pill")).toHaveStyle({ flexShrink: 1, maxWidth: "100%" });
    });

    it("limits only the overlay, never the caption below the photo", async () => {
      const long = `${LONG_NAME} `.repeat(10).trim();
      await showWorstCase(long);
      const caption = screen.getByTestId("caption");
      expect(caption).not.toHaveProp("numberOfLines");
      expect(caption).toHaveTextContent(long);
      const risks = findClippingRisks(screen.toJSON());
      // The only limits are the two overlay edges and their pills. Nothing
      // under the caption limits its text.
      const edge = ["/View/View/View: maxHeight=50%", "/View/View/View: overflow=hidden"];
      const pill = "/View/View/View/View/View/Text: numberOfLines";
      expect(risks).toEqual([...edge, pill, ...edge, pill]);
    });

    it("puts the caption after the photo, outside the box with the fixed ratio", async () => {
      await showWorstCase("A caption");
      const media = screen.getByTestId("card-media");
      const caption = screen.getByTestId("card-caption");
      expect(within(media).queryByTestId("caption")).toBeNull();
      expect(caption.parent).toBe(screen.getByTestId("card"));
      expect(screen.getByTestId("card")).not.toHaveStyle({ aspectRatio: expect.anything() });
    });
  });

  it("does not truncate a pill outside a card", async () => {
    await renderWithTheme(<Pill scrim="dark">{LONG_NAME}</Pill>);
    expect(screen.getByText(LONG_NAME)).not.toHaveProp("numberOfLines");
  });

  it("uses the card radius", async () => {
    await renderWithTheme(
      <MediaCard aspectRatio={1} dominantColor={VERY_DARK} label="A photo" testID="card" />,
    );
    const radius = (byID("card-photo").props.style as { borderRadius?: number }[])
      .map((s) => s.borderRadius)
      .find((r) => r !== undefined);
    expect(radius).toBeGreaterThanOrEqual(28);
    expect(radius).toBeLessThanOrEqual(36);
  });
});

describe("TextCard", () => {
  const short = "Morning light on the river.";
  const medium = "word ".repeat(40).trim();
  const long = "word ".repeat(200).trim();

  it("picks the layout by length, with the thresholds in one place", () => {
    expect(textPostLayout(short)).toBe("display");
    expect(textPostLayout("x".repeat(TEXT_POST_LAYOUT.displayMax))).toBe("display");
    expect(textPostLayout("x".repeat(TEXT_POST_LAYOUT.displayMax + 1))).toBe("body");
    expect(textPostLayout("x".repeat(TEXT_POST_LAYOUT.bodyMax))).toBe("body");
    expect(textPostLayout("x".repeat(TEXT_POST_LAYOUT.bodyMax + 1))).toBe("article");
    expect(textPostLayout(short, "A title")).toBe("article");
    expect(textPostLayout(short, "  ")).toBe("display");
    expect(textPostLayout("")).toBe("display");
  });

  it("counts an emoji as one character", () => {
    expect(textPostLayout("👩🏽‍🎨".repeat(TEXT_POST_LAYOUT.displayMax))).toBe("display");
  });

  it("sets short text in display type", async () => {
    await renderWithTheme(<TextCard text={short} />);
    expect(screen.getByText(short)).toHaveStyle({ fontSize: 34 });
  });

  it("sets medium text in body type, in full", async () => {
    await renderWithTheme(<TextCard text={medium} />);
    expect(screen.getByText(medium)).toHaveStyle({ fontSize: 17 });
  });

  it("turns long text into an article with an excerpt and a link", async () => {
    const onPress = jest.fn();
    await renderWithTheme(
      <TextCard
        text={long}
        title={LONG_NAME}
        readMore={{ label: "Read more", onPress, href: "/posts/1" }}
      />,
    );
    expect(screen.getByRole("heading", { name: LONG_NAME })).toBeOnTheScreen();
    const excerpt = screen.getByText(/…$/);
    expect(String((excerpt.props as { children?: unknown }).children).length).toBeLessThanOrEqual(
      TEXT_POST_LAYOUT.excerptLength + 1,
    );
    await fireEvent.press(screen.getByRole("link", { name: "Read more" }));
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("link", { name: "Read more" })).toHaveStyle({ minHeight: touch.min });
  });

  it("shows the full text in place when the caller expands it", async () => {
    const untitled = `${"word ".repeat(120)}end of the post`;
    expect(textPostLayout(untitled)).toBe("article");
    const onPress = jest.fn();
    await renderWithTheme(
      <TextCard text={untitled} readMore={{ label: "Read more", onPress, expanded: false }} />,
    );
    const button = screen.getByRole("button", { name: "Read more", expanded: false });
    expect(button).toHaveStyle({ minHeight: touch.min, minWidth: touch.min });
    expect(screen.queryByText(/end of the post/)).toBeNull();
    await fireEvent.press(button);
    expect(onPress).toHaveBeenCalledTimes(1);
    // The card holds no state. The caller passes the new one.
    expect(screen.queryByText(/end of the post/)).toBeNull();

    await renderWithTheme(
      <TextCard text={untitled} readMore={{ label: "Show less", onPress, expanded: true }} />,
    );
    expect(screen.getByText(untitled.trim())).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: "Show less", expanded: true })).toBeOnTheScreen();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("renders an empty post without failing", async () => {
    await renderWithTheme(<TextCard text="" testID="card" />);
    expect(screen.getByTestId("card")).toBeOnTheScreen();
  });

  describe.each(SETUPS)("in $scheme, $direction", ({ scheme, direction }) => {
    const text = direction === "rtl" ? LONG_RTL_NAME : LONG_NAME;
    it("sets nothing that would clip text when it grows", async () => {
      await renderWithTheme(
        <Screen>
          <TextCard text={text} />
          <TextCard text={`${text} `.repeat(30)} title={text} />
        </Screen>,
        { scheme, direction },
      );
      expect(findClippingRisks(screen.toJSON())).toEqual([]);
      for (const node of screen.getAllByText(text)) {
        expect(node).toHaveStyle({ color: palettes[scheme].onPanel });
      }
    });
  });
});

describe("EmptyState", () => {
  it("shows a heading, a body and an action button", async () => {
    const onPress = jest.fn();
    await renderWithTheme(
      <EmptyState
        icon="users"
        title={LONG_NAME}
        body={LONG_RTL_NAME}
        action={{ label: "Explore", onPress }}
      />,
      { direction: "rtl" },
    );
    expect(screen.getByRole("heading", { name: LONG_NAME })).toBeOnTheScreen();
    expect(screen.getByText(LONG_RTL_NAME)).toBeOnTheScreen();
    const button = screen.getByRole("button", { name: "Explore" });
    expect(button).toHaveStyle({ minHeight: touch.min });
    await fireEvent.press(button);
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("img")).toBeNull();
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
  });

  it("draws no surface of its own, so it never stacks a box in a panel", async () => {
    await renderWithTheme(<EmptyState icon="lock" title="Title" body="Body" testID="empty" />);
    const boxes: string[] = [];
    const visit = (node: unknown) => {
      if (node === null || typeof node !== "object") return;
      const { props, children } = node as { props: { style?: unknown }; children?: unknown[] };
      const style = Object.assign({}, ...[props.style].flat()) as { backgroundColor?: string };
      // react-native-svg marks its canvas transparent, which paints nothing.
      const fill = style.backgroundColor;
      if (fill !== undefined && fill !== "transparent") boxes.push(fill);
      for (const child of children ?? []) visit(child);
    };
    visit(screen.toJSON());
    expect(boxes).toEqual([]);
  });

  it("leaves the action out when there is none", async () => {
    await renderWithTheme(<EmptyState icon="lock" title="Title" body="" />);
    expect(screen.queryByRole("button")).toBeNull();
  });

  it.each(["light", "dark"] as const)("draws in the frame's colours in %s", async (scheme) => {
    await renderWithTheme(
      <Screen>
        <EmptyState icon="lock" title="Title" body="Body" testID="empty" />
      </Screen>,
      { scheme },
    );
    const empty = within(screen.getByTestId("empty"));
    expect(empty.getByText("Title")).toHaveStyle({ color: palettes[scheme].onFrame });
    expect(empty.getByText("Body")).toHaveStyle({ color: palettes[scheme].onFrameMuted });
  });
});
