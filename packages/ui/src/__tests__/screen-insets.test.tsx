import { render, screen } from "@testing-library/react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Screen } from "../components/Screen";
import { Text } from "../components/Text";
import { type Direction, ThemeProvider } from "../theme/ThemeProvider";
import { layout } from "../tokens/scale";

type Insets = { top: number; right: number; bottom: number; left: number };
type JsonNode = {
  props: { contentContainerStyle?: unknown };
  children: (JsonNode | string)[] | null;
};

type Padding = {
  paddingTop?: number;
  paddingBottom?: number;
  paddingHorizontal?: number;
  paddingStart?: number;
  paddingEnd?: number;
  paddingLeft?: number;
  paddingRight?: number;
};

/** The style of the scroll content, which keeps it inside the safe area. */
function paddingOf(node: JsonNode | string | null): Padding | undefined {
  if (node === null || typeof node === "string") return undefined;
  const style = node.props.contentContainerStyle;
  if (style && typeof style === "object") return style as Padding;
  for (const child of node.children ?? []) {
    const found = paddingOf(child);
    if (found) return found;
  }
  return undefined;
}

async function renderScreen(
  insets: Insets,
  direction: Direction,
  edges?: ("left" | "right" | "top")[],
  endSpace?: number,
) {
  const view = await render(
    <SafeAreaProvider initialMetrics={{ frame: { x: 0, y: 0, width: 780, height: 360 }, insets }}>
      <ThemeProvider direction={direction}>
        <Screen
          {...(edges !== undefined && { edges })}
          {...(endSpace !== undefined && { endSpace })}
        >
          <Text>Content</Text>
        </Screen>
      </ThemeProvider>
    </SafeAreaProvider>,
  );
  const style = paddingOf(view.toJSON() as unknown as JsonNode);
  if (!style) throw new Error("No padded box in the screen");
  return style;
}

// A phone on its side has its notch on one edge only.
const NOTCH_LEFT = { top: 0, right: 0, bottom: 21, left: 47 };
const NOTCH_RIGHT = { top: 0, right: 47, bottom: 21, left: 0 };

describe.each(["ltr", "rtl"] as Direction[])("Screen with a notch on one side, %s", (direction) => {
  it.each([
    ["left", NOTCH_LEFT],
    ["right", NOTCH_RIGHT],
  ])("keeps content clear of a notch on the %s", async (_side, insets) => {
    const style = await renderScreen(insets, direction);
    // Equal padding on both sides covers the notch whichever way the layout
    // runs. Padding by start, end, left or right could land on the wrong edge.
    expect(style.paddingHorizontal).toBe(47 + layout.gutter);
    for (const key of ["paddingStart", "paddingEnd", "paddingLeft", "paddingRight"] as const) {
      expect(style[key]).toBeUndefined();
    }
  });

  it("ignores the inset of an edge the caller leaves out", async () => {
    const style = await renderScreen(NOTCH_LEFT, direction, ["right"]);
    expect(style.paddingHorizontal).toBe(layout.gutter);
  });
});

describe("Screen under floating chrome", () => {
  it("adds the end space after the content, for a tab bar that floats over it", async () => {
    const style = await renderScreen(NOTCH_LEFT, "ltr", ["top"], 96);
    expect(style.paddingBottom).toBe(layout.gutter + 96);
  });

  it("adds nothing without it", async () => {
    const style = await renderScreen(NOTCH_LEFT, "ltr");
    expect(style.paddingBottom).toBe(NOTCH_LEFT.bottom + layout.gutter);
  });
});

describe("Screen and iOS inset adjustment", () => {
  // The padding already keeps content in the safe area, and a scroll event
  // does not report insets that iOS adds, so the tab bar would misread the
  // list's ends.
  it("turns off the insets iOS would add on its own", async () => {
    await render(
      <SafeAreaProvider
        initialMetrics={{ frame: { x: 0, y: 0, width: 390, height: 844 }, insets: NOTCH_LEFT }}
      >
        <ThemeProvider>
          <Screen testID="screen">
            <Text>Content</Text>
          </Screen>
        </ThemeProvider>
      </SafeAreaProvider>,
    );
    expect(screen.getByTestId("screen-scroll")).toHaveProp(
      "contentInsetAdjustmentBehavior",
      "never",
    );
  });
});
