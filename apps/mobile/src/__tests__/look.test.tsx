import { type ColorScheme, palettes, radius } from "@whitespace/ui";
import { renderRouter, screen } from "expo-router/testing-library";
import { StatusBar } from "expo-status-bar";
import * as ReactNative from "react-native";
import RootLayout from "../app/_layout";
import NotFoundScreen from "../app/+not-found";
import HomeScreen from "../app/index";
import { navigationTheme } from "../theme/navigation";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

jest.mock("expo-status-bar", () => ({ StatusBar: jest.fn(() => null) }));

const routes = { _layout: RootLayout, index: HomeScreen, "+not-found": NotFoundScreen };

type HostNode = {
  props: { style?: unknown };
  parent: HostNode | null;
};

type Style = { backgroundColor?: string; borderRadius?: number; color?: string };

function flatStyle(style: unknown): Style {
  if (Array.isArray(style)) return Object.assign({}, ...style.map(flatStyle));
  if (style && typeof style === "object") return style as Style;
  return {};
}

/** The nearest ancestor that paints a background: the surface the text sits on. */
function surfaceOf(text: string) {
  let node = (screen.getByText(text) as unknown as HostNode).parent;
  while (node !== null) {
    const style = flatStyle(node.props.style);
    if (style.backgroundColor !== undefined) return style;
    node = node.parent;
  }
  throw new Error(`No surface under "${text}"`);
}

function colorOf(text: string | RegExp) {
  return flatStyle((screen.getByText(text) as unknown as HostNode).props.style).color;
}

afterEach(() => {
  jest.restoreAllMocks();
});

describe.each(["light", "dark"] as ColorScheme[])("in %s", (scheme) => {
  const colors = palettes[scheme];

  beforeEach(() => {
    jest.spyOn(ReactNative, "useColorScheme").mockReturnValue(scheme);
  });

  it("shows the home screen as a panel on the frame", async () => {
    await renderRouter(routes, { initialUrl: "/" });
    const panel = surfaceOf("Welcome to Whitespace");
    expect(panel.backgroundColor).toBe(colors.panel);
    expect(panel.borderRadius).toBeGreaterThanOrEqual(28);
    expect(panel.borderRadius).toBeLessThanOrEqual(36);
    expect(colorOf("Welcome to Whitespace")).toBe(colors.onPanel);

    // The date sits on the frame, under the panel.
    expect(colorOf(/\d{4}/)).toBe(colors.onFrameMuted);
  });

  it("shows the not-found screen as a panel with a link on the frame", async () => {
    await renderRouter(routes, { initialUrl: "/does-not-exist" });
    expect(surfaceOf("This page does not exist.")).toMatchObject({
      backgroundColor: colors.panel,
      borderRadius: radius.panel,
    });
    expect(colorOf("This page does not exist.")).toBe(colors.onPanel);
    expect(surfaceOf("Go to the home screen").backgroundColor).toBe(colors.frame);
    expect(colorOf("Go to the home screen")).toBe(colors.onFrame);
  });

  it("lets the not-found link label shrink beside its arrow", async () => {
    await renderRouter(routes, { initialUrl: "/does-not-exist" });
    const label = screen.getByText("Go to the home screen") as unknown as HostNode;
    expect(label.parent?.props.style).toMatchObject({ flexShrink: 1, minWidth: 0 });
  });

  it("gives the status bar light content for the near-black frame", async () => {
    await renderRouter(routes, { initialUrl: "/" });
    expect(jest.mocked(StatusBar)).toHaveBeenCalledWith(
      expect.objectContaining({ style: "light" }),
      undefined,
    );
  });

  it("colours navigation from the frame tokens", () => {
    const theme = navigationTheme(colors);
    expect(theme.dark).toBe(true);
    expect(theme.colors).toMatchObject({
      background: colors.frame,
      card: colors.frame,
      text: colors.onFrame,
      primary: colors.onFrame,
      border: colors.frameHairline,
    });
  });
});

// app.json cannot import a token, so it repeats the frame colour. The native
// root view shows it before the first screen draws. This keeps the two equal.
describe("launch background", () => {
  it("is the frame colour in both themes", () => {
    const config = require("../../app.json") as { expo: { backgroundColor?: string } };
    expect(config.expo.backgroundColor).toBe(palettes.light.frame);
    expect(config.expo.backgroundColor).toBe(palettes.dark.frame);
  });
});
