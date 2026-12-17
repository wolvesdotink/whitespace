import { fireEvent, screen } from "@testing-library/react-native";
import { Platform } from "react-native";
import { IconButton } from "../components/IconButton";
import { renderWithTheme } from "../test-utils";
import { touch } from "../tokens/scale";

describe("IconButton", () => {
  it("is a button named by its label", async () => {
    const onPress = jest.fn();
    await renderWithTheme(<IconButton icon="close" label="Close" onPress={onPress} />);
    fireEvent.press(screen.getByRole("button", { name: "Close" }));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("hides its icon from screen readers, so the label is read once", async () => {
    await renderWithTheme(<IconButton icon="close" label="Close" onPress={() => {}} />);
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("has a touch target of at least 44 by 44 pt", async () => {
    expect(touch.min).toBeGreaterThanOrEqual(44);
    await renderWithTheme(<IconButton icon="close" label="Close" onPress={() => {}} />);
    const button = screen.getByRole("button", { name: "Close" });
    expect(button).toHaveStyle({ minWidth: touch.min, minHeight: touch.min });
  });

  it("takes no press while disabled, and says it is unavailable", async () => {
    const onPress = jest.fn();
    await renderWithTheme(<IconButton icon="heart" label="Like" onPress={onPress} disabled />);
    const button = screen.getByRole("button", { name: "Like" });
    fireEvent.press(button);
    expect(onPress).not.toHaveBeenCalled();
    expect(button).toBeDisabled();
  });

  // Pressable turns `aria-selected` into `accessibilityState.selected`.
  const stateOf = (name: string) => {
    const props = screen.getByRole("button", { name }).props as {
      accessibilityState?: { selected?: boolean };
      "aria-pressed"?: boolean;
    };
    return { selected: props.accessibilityState?.selected, pressed: props["aria-pressed"] };
  };

  describe("as a toggle", () => {
    it.each([true, false])("reports selected=%s on iOS and Android", async (active) => {
      await renderWithTheme(
        <IconButton icon="heart" label="Like" active={active} onPress={() => {}} />,
      );
      expect(stateOf("Like")).toEqual({ selected: active, pressed: undefined });
    });

    // The web button role does not allow aria-selected.
    it.each([true, false])("reports pressed=%s on the web", async (active) => {
      const os = jest.replaceProperty(Platform, "OS", "web");
      try {
        await renderWithTheme(
          <IconButton icon="heart" label="Like" active={active} onPress={() => {}} />,
        );
        expect(stateOf("Like")).toEqual({ selected: undefined, pressed: active });
      } finally {
        os.restore();
      }
    });
  });

  it.each(["ios", "web"] as const)("has no toggle state as a plain button on %s", async (os) => {
    const platform = jest.replaceProperty(Platform, "OS", os);
    try {
      await renderWithTheme(<IconButton icon="close" label="Close" onPress={() => {}} />);
      expect(stateOf("Close")).toEqual({ selected: undefined, pressed: undefined });
    } finally {
      platform.restore();
    }
  });

  it("does not compile without a label", () => {
    const typeCheck = () => (
      // @ts-expect-error An icon button needs a label for screen readers.
      <IconButton icon="close" onPress={() => {}} />
    );
    expect(typeCheck).toBeDefined();
  });

  it("refuses an empty label at run time", async () => {
    const error = jest.spyOn(console, "error").mockImplementation(() => {});
    await expect(
      renderWithTheme(<IconButton icon="close" label=" " onPress={() => {}} />),
    ).rejects.toThrow("needs a label");
    error.mockRestore();
  });
});
