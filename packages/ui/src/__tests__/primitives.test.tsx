import { screen } from "@testing-library/react-native";
import type { ReactElement } from "react";
import { IconButton } from "../components/IconButton";
import { Panel } from "../components/Panel";
import { Pill } from "../components/Pill";
import { Screen } from "../components/Screen";
import { Text } from "../components/Text";
import { Logo } from "../Logo";
import { findClippingRisks, PHONE_METRICS, renderWithTheme, SETUPS } from "../test-utils";
import { palettes } from "../tokens/colors";
import { typeScale } from "../tokens/typography";

// Made-up names at 60 characters, the longest display name in the worst-case
// fixtures of docs/PLAN.md, in a left-to-right and a right-to-left script.
const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
const LONG_RTL_NAME = "عبد الرحمن بن محمد بن عبد الله الأنصاري الخزرجي البغدادي نور";

it("uses 60-character fixtures", () => {
  expect([...LONG_NAME]).toHaveLength(60);
  expect([...LONG_RTL_NAME]).toHaveLength(60);
});

/** Every primitive, holding the long names, as a screen would place them. */
function Showcase({ name }: { name: string }) {
  return (
    <Screen testID="screen">
      <Logo width={48} />
      <Panel testID="panel">
        <Text variant="display">{name}</Text>
        <Text variant="title">{name}</Text>
        <Text>{name}</Text>
        <Text variant="label">{name}</Text>
        <Text variant="caption" tone="muted">
          {name}
        </Text>
        <Pill scrim="dark" icon="heart">
          {name}
        </Pill>
        <Pill scrim="light">{name}</Pill>
        <IconButton icon="back" label={name} onPress={() => {}} />
      </Panel>
    </Screen>
  );
}

// jest-expo mocks expo-font so the font never reports loaded. Both cases are
// tested below, so this list covers the fallback.
describe.each(SETUPS)("in $scheme, $direction", ({ scheme, direction }) => {
  const name = direction === "rtl" ? LONG_RTL_NAME : LONG_NAME;
  const show = (ui: ReactElement) => renderWithTheme(ui, { scheme, direction });

  it("renders every primitive with a 60-character name", async () => {
    await show(<Showcase name={name} />);
    expect(screen.getAllByText(name)).toHaveLength(7);
    expect(screen.getByRole("button", { name })).toBeOnTheScreen();
  });

  it("sets nothing that would clip text when it grows", async () => {
    await show(<Showcase name={name} />);
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
  });

  it("paints the frame and the panel from the theme", async () => {
    await show(<Showcase name={name} />);
    expect(screen.getByTestId("screen")).toHaveStyle({
      backgroundColor: palettes[scheme].frame,
    });
    expect(screen.getByTestId("panel")).toHaveStyle({
      backgroundColor: palettes[scheme].panel,
    });
  });
});

describe("text and the system font size", () => {
  it("leaves font scaling on and the size to the system", async () => {
    await renderWithTheme(<Text variant="display">{LONG_NAME}</Text>);
    const text = screen.getByText(LONG_NAME);
    expect(text).not.toHaveProp("allowFontScaling", false);
    expect(text).not.toHaveProp("maxFontSizeMultiplier");
    expect(text).not.toHaveProp("numberOfLines");
  });

  it("sets a variant at a factor of its size and line height, and leaves font scaling on", async () => {
    const body = typeScale.body;
    await renderWithTheme(
      <>
        <Text>whole</Text>
        <Text scale={0.5}>half</Text>
      </>,
    );
    expect(screen.getByText("whole")).toHaveStyle({
      fontSize: body.fontSize,
      lineHeight: body.lineHeight,
    });
    const half = screen.getByText("half");
    expect(half).toHaveStyle({ fontSize: body.fontSize / 2, lineHeight: body.lineHeight / 2 });
    expect(half).not.toHaveProp("allowFontScaling", false);
  });

  it("does not compile with props that cap the font size", () => {
    const typeChecks = () => [
      // @ts-expect-error Text always follows the system font size.
      <Text key="a" allowFontScaling={false} />,
      // @ts-expect-error Text always follows the system font size.
      <Text key="b" maxFontSizeMultiplier={1.2} />,
      // @ts-expect-error Text takes its style from the type scale.
      <Text key="c" style={{ fontSize: 12 }} />,
    ];
    expect(typeChecks).toBeDefined();
  });

  it("keeps the layout free of clipping at a 200 percent font scale", async () => {
    // React Native scales text natively, so Jest cannot see the larger glyphs.
    // What it can check: with the system reporting 200 percent, no component
    // reads the scale to shrink text, and nothing caps it.
    const rn = jest.requireActual("react-native") as typeof import("react-native");
    const spy = jest
      .spyOn(rn, "useWindowDimensions")
      .mockReturnValue({ ...PHONE_METRICS.frame, scale: 3, fontScale: 2 });
    jest.spyOn(rn.PixelRatio, "getFontScale").mockReturnValue(2);
    await renderWithTheme(<Showcase name={LONG_NAME} />);
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
    for (const text of screen.getAllByText(LONG_NAME)) {
      expect(text).not.toHaveProp("allowFontScaling", false);
    }
    spy.mockRestore();
    jest.restoreAllMocks();
  });
});

describe("findClippingRisks", () => {
  it("reports what it claims to find", async () => {
    const { View, Text: NativeText } = jest.requireActual(
      "react-native",
    ) as typeof import("react-native");
    await renderWithTheme(
      <View style={{ height: 40 }}>
        <NativeText numberOfLines={1}>{LONG_NAME}</NativeText>
        <View style={{ maxHeight: 20, overflow: "hidden" }}>
          <NativeText allowFontScaling={false} maxFontSizeMultiplier={1.5}>
            {LONG_NAME}
          </NativeText>
        </View>
      </View>,
    );
    expect(findClippingRisks(screen.toJSON())).toEqual([
      "/View: height=40",
      "/View/Text: numberOfLines",
      "/View/View: maxHeight=20",
      "/View/View: overflow=hidden",
      "/View/View/Text: maxFontSizeMultiplier",
      "/View/View/Text: allowFontScaling=false",
    ]);
  });
});

it.each([
  ["on a phone", { width: 360, fontScale: 1 }, 24],
  ["at 200 percent zoom in a browser", { width: 195, fontScale: 1 }, 16],
  ["with text twice as large on a phone", { width: 390, fontScale: 2 }, 16],
])("keeps the text of a panel %s off its edge", async (_, window, padding) => {
  const rn = jest.requireActual("react-native") as typeof import("react-native");
  const spy = jest
    .spyOn(rn, "useWindowDimensions")
    .mockReturnValue({ height: 780, scale: 2, ...window });
  await renderWithTheme(
    <Panel testID="panel">
      <Text>Photography</Text>
    </Panel>,
  );
  expect(screen.getByTestId("panel")).toHaveStyle({ padding });
  spy.mockRestore();
});
