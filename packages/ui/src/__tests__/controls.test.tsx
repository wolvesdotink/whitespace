import { fireEvent, screen } from "@testing-library/react-native";
import { Panel } from "../components/Panel";
import { PillButton } from "../components/PillButton";
import { LONG_RTL_NAME } from "../fixtures";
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
});
