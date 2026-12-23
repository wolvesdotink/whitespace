// What the phone's keyboard does to a screen, on made-up measures: Jest lays nothing out.

import { act, fireEvent, render, renderHook, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@whitespace/ui";
import { DeviceEventEmitter, TextInput } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { FieldScroll, useKeyboardCover } from "../components/keyboard";
import { PHONE } from "../testing/screens";

const says = (name: string, screenY: number) =>
  act(async () => {
    DeviceEventEmitter.emit(name, { duration: 0, easing: "keyboard", endCoordinates: { screenY } });
  });
const from = (top: number, bottom: number) => ({ getBoundingClientRect: () => ({ top, bottom }) });

it("gives a screen that opens while the keyboard leaves its whole height back", async () => {
  await says("keyboardDidShow", 500);
  await says("keyboardWillHide", 780);
  const { result } = await renderHook(useKeyboardCover);
  Object.assign(result.current.box, { current: from(0, 780) });
  await act(async () => result.current.onLayout());
  expect(result.current.covered).toBe(280);
  await says("keyboardDidHide", 780);
  expect(result.current.covered).toBe(0);
});

it("leaves a tapped field in full view where it is, and shows what follows it once the keyboard comes", async () => {
  let end = 780;
  const scrollTo = jest.fn();
  const area = {
    contains: () => true,
    scrollTop: 40,
    getBoundingClientRect: () => ({ top: 0, bottom: end }),
  };
  const tapped = jest.spyOn(TextInput.State, "currentlyFocusedInput").mockReturnValue(undefined);
  await render(
    <SafeAreaProvider initialMetrics={PHONE}>
      <ThemeProvider scheme="light">
        <FieldScroll
          testID="scroll"
          ref={(view) => {
            if (view !== null) Object.assign(view, { scrollTo, getNativeScrollRef: () => area });
          }}
        >
          <TextInput
            ref={(view) => {
              if (view === null) return;
              tapped.mockReturnValue(Object.assign(view, from(300, 700)));
            }}
          />
        </FieldScroll>
      </ThemeProvider>
    </SafeAreaProvider>,
  );
  const scroll = screen.getByTestId("scroll");
  await fireEvent(scroll, "layout", { nativeEvent: {} });
  scrollTo.mockClear();
  await fireEvent(scroll, "focus");
  expect(scrollTo).not.toHaveBeenCalled();
  end = 720;
  await fireEvent(scroll, "layout", { nativeEvent: {} });
  expect(scrollTo).toHaveBeenCalledTimes(1);
});
