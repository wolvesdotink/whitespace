import { fireEvent, screen } from "@testing-library/react-native";
import { Panel } from "../components/Panel";
import { PillButton } from "../components/PillButton";
import { SegmentedControl } from "../components/SegmentedControl";
import { StatsBar } from "../components/StatsBar";
import { LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { findClippingRisks, renderWithTheme, SETUPS } from "../test-utils";
import { palettes } from "../tokens/colors";
import { touch } from "../tokens/scale";

describe.each(SETUPS)("controls in $scheme and $direction", (setup) => {
  const colors = palettes[setup.scheme];
  it.each(["primary", "outline"] as const)("keeps the %s action one target", async (variant) => {
    const onPress = jest.fn();
    await renderWithTheme(
      <Panel>
        <PillButton variant={variant} label={LONG_RTL_NAME} onPress={onPress} />
      </Panel>,
      setup,
    );
    const target = screen.getByRole("button", { name: LONG_RTL_NAME });
    expect(target).toHaveStyle({ minHeight: touch.min, minWidth: touch.min });
    expect(screen.getByText(LONG_RTL_NAME)).toHaveStyle({
      color: variant === "primary" ? colors.panel : colors.onPanel,
    });
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
    await fireEvent.press(target);
    expect(onPress).toHaveBeenCalledTimes(1);
  });
  it("inverts the selected segment and reports the requested key", async () => {
    const onSelect = jest.fn();
    await renderWithTheme(
      <Panel padding="sm">
        <SegmentedControl
          items={[
            { key: "a", icon: "user", label: LONG_NAME },
            { key: "b", icon: "camera", label: LONG_RTL_NAME },
          ]}
          selectedKey="a"
          onSelect={onSelect}
          positionLabel={(item) => item.label}
        />
      </Panel>,
      setup,
    );
    expect(screen.getByTestId("tab-a")).toHaveStyle({ backgroundColor: colors.onPanel });
    await fireEvent.press(screen.getByTestId("tab-b"));
    expect(onSelect).toHaveBeenCalledWith("b");
  });
  it("allows metadata to wrap in reading order", async () => {
    await renderWithTheme(
      <StatsBar
        items={[
          { key: "a", icon: "camera", label: LONG_NAME },
          { key: "b", icon: "user", label: LONG_RTL_NAME },
        ]}
      />,
      setup,
    );
    const labels = screen.getAllByText(/.+/);
    expect(labels).toHaveLength(2);
    expect(labels[0]).toHaveTextContent(LONG_NAME);
    expect(labels[1]).toHaveTextContent(LONG_RTL_NAME);
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
    expect(screen.queryByRole("img")).toBeNull();
  });
});
