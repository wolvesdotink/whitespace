import { screen } from "@testing-library/react-native";
import { IconButton } from "../components/IconButton";
import { Panel } from "../components/Panel";
import { Pill } from "../components/Pill";
import { Screen } from "../components/Screen";
import { Text } from "../components/Text";
import { Logo } from "../Logo";
import { findClippingRisks, renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";
import { typeScale } from "../tokens/typography";

// A made-up name at 60 characters, the longest display name in the worst-case
// fixtures of docs/PLAN.md.
const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";

/** Every primitive, holding a long name, as a screen would place them. */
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

it("sets nothing that would clip text when it grows", async () => {
  await renderWithTheme(<Showcase name={LONG_NAME} />, { scheme: "light", direction: "ltr" });
  expect(findClippingRisks(screen.toJSON())).toEqual([]);
});

it.each(["light", "dark"] as const)("paints the frame and the panel in %s", async (scheme) => {
  await renderWithTheme(<Showcase name={LONG_NAME} />, { scheme, direction: "ltr" });
  expect(screen.getByTestId("screen")).toHaveStyle({ backgroundColor: palettes[scheme].frame });
  expect(screen.getByTestId("panel")).toHaveStyle({ backgroundColor: palettes[scheme].panel });
});

describe("text and the system font size", () => {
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
