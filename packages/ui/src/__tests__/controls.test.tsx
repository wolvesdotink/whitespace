import { fireEvent, screen } from "@testing-library/react-native";
import { Panel } from "../components/Panel";
import { PillButton } from "../components/PillButton";
import { LONG_RTL_NAME } from "../fixtures";
import { findClippingRisks, renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";
import { touch } from "../tokens/scale";

const SETUP = { scheme: "dark", direction: "rtl" } as const;

describe("controls in dark and rtl", () => {
  const colors = palettes[SETUP.scheme];
  it.each(["primary", "soft"] as const)("keeps the %s action one target", async (variant) => {
    const onPress = jest.fn();
    await renderWithTheme(
      <Panel>
        <PillButton variant={variant} label={LONG_RTL_NAME} onPress={onPress} />
      </Panel>,
      SETUP,
    );
    const target = screen.getByRole("button", { name: LONG_RTL_NAME });
    expect(target).toHaveStyle({ minHeight: touch.control, minWidth: touch.control });
    expect(screen.getByText(LONG_RTL_NAME)).toHaveStyle({
      color: variant === "primary" ? colors.panel : colors.onPanel,
    });
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
    await fireEvent.press(target);
    expect(onPress).toHaveBeenCalledTimes(1);
  });
});
