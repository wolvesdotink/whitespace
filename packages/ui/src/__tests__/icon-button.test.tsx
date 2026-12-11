import { fireEvent, screen } from "@testing-library/react-native";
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

  it("reports the active state", async () => {
    await renderWithTheme(<IconButton icon="heart" label="Like" active onPress={() => {}} />);
    expect(screen.getByRole("button", { name: "Like" })).toBeSelected();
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
