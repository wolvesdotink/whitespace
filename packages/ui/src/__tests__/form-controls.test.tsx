import { fireEvent, screen } from "@testing-library/react-native";
import { useState } from "react";
import { StyleSheet } from "react-native";
import { Checkbox } from "../components/Checkbox";
import { Notice } from "../components/Notice";
import { Panel } from "../components/Panel";
import { PillButton } from "../components/PillButton";
import { TextField } from "../components/TextField";
import { LONG_NAME, LONG_RTL_NAME } from "../fixtures";
import { findClippingRisks, renderWithTheme } from "../test-utils";
import { palettes } from "../tokens/colors";
import { touch } from "../tokens/scale";

function Field({ error, multiline }: { error?: string; multiline?: boolean }) {
  const [value, setValue] = useState("");
  return (
    <Panel>
      <TextField
        label={LONG_NAME}
        value={value}
        onChangeText={setValue}
        hint={LONG_RTL_NAME}
        {...(error !== undefined && { error })}
        {...(multiline !== undefined && { multiline })}
        testID="field"
      />
    </Panel>
  );
}

function Box() {
  const [checked, setChecked] = useState(false);
  return (
    <Panel>
      <Checkbox label={LONG_RTL_NAME} checked={checked} onChange={setChecked} />
    </Panel>
  );
}

const SETUP = { scheme: "dark", direction: "rtl" } as const;

describe("form controls in dark and rtl", () => {
  const colors = palettes[SETUP.scheme];

  it("names a text field by its label and takes text", async () => {
    await renderWithTheme(<Field />, SETUP);
    const input = screen.getByLabelText(LONG_NAME);
    expect(input).toHaveProp("accessibilityHint", LONG_RTL_NAME);
    expect(input).toHaveStyle({ minHeight: touch.control, color: colors.onPanel });
    // The outline meets 3:1, so it uses the muted colour, not the hairline.
    expect(input).toHaveStyle({ borderColor: colors.onPanelMuted });
    await fireEvent.changeText(input, LONG_RTL_NAME);
    expect(input).toHaveProp("value", LONG_RTL_NAME);
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
  });

  it.each([false, true])(
    "takes the same room with and without the focus, multiline %s",
    async (multiline) => {
      await renderWithTheme(<Field multiline={multiline} />, SETUP);
      const input = screen.getByTestId("field");
      const room = () => {
        const { minHeight, maxHeight, borderWidth, margin } = StyleSheet.flatten(
          input.props["style"],
        );
        const around = 2 * margin;
        return [minHeight + around, maxHeight && maxHeight + around, borderWidth + margin];
      };
      const without = room();
      await fireEvent(input, "focus");
      expect(input).toHaveStyle({ borderColor: colors.onPanel });
      expect(room()).toEqual(without);
    },
  );

  it("shows an error with an icon, a strong outline and an alert", async () => {
    await renderWithTheme(<Field error={LONG_NAME} multiline />, SETUP);
    const input = screen.getByTestId("field");
    expect(input).toHaveProp("aria-invalid", true);
    expect(input).toHaveProp("accessibilityHint", `${LONG_NAME} ${LONG_RTL_NAME}`);
    expect(input).toHaveStyle({ borderColor: colors.onPanel });
    expect(screen.getByRole("alert")).toHaveTextContent(LONG_NAME);
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
  });

  it("makes a checkbox one target with its state", async () => {
    await renderWithTheme(<Box />, SETUP);
    const box = screen.getByRole("checkbox", { name: LONG_RTL_NAME });
    expect(box).toHaveStyle({ minHeight: touch.min });
    expect(box).not.toBeChecked();
    await fireEvent.press(box);
    expect(screen.getByRole("checkbox", { name: LONG_RTL_NAME })).toBeChecked();
    expect(findClippingRisks(screen.toJSON())).toEqual([]);
  });

  it("announces a notice and offers its action", async () => {
    const onPress = jest.fn();
    await renderWithTheme(
      <Panel>
        <Notice text={LONG_NAME} action={{ label: LONG_RTL_NAME, onPress }} />
      </Panel>,
      SETUP,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(LONG_NAME);
    await fireEvent.press(screen.getByRole("button", { name: LONG_RTL_NAME }));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("turns a button off while its action runs", async () => {
    const onPress = jest.fn();
    await renderWithTheme(
      <Panel>
        <PillButton variant="primary" label={LONG_NAME} onPress={onPress} disabled />
      </Panel>,
      SETUP,
    );
    const button = screen.getByRole("button", { name: LONG_NAME });
    expect(button).toBeDisabled();
    expect(button).toHaveStyle({ backgroundColor: colors.panelControl });
    await fireEvent.press(button);
    expect(onPress).not.toHaveBeenCalled();
  });
});
