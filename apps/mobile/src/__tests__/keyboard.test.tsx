// What the phone's keyboard does to a screen, on made-up measures: Jest lays nothing out.

import { act, fireEvent, render, renderHook, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@whitespace/ui";
import type { ReactNode } from "react";
import { DeviceEventEmitter, StyleSheet, TextInput, View, type ViewProps } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { BottomBar } from "../components/BottomBar";
import { FieldScroll, useKeyboardCover } from "../components/keyboard";
import { PHONE } from "../testing/screens";

jest.mock("expo-router", () => ({ useIsFocused: () => true }));

const says = (name: string, screenY: number) =>
  act(async () => {
    DeviceEventEmitter.emit(name, { duration: 0, easing: "keyboard", endCoordinates: { screenY } });
  });
const from = (top: number, bottom: number) => ({ getBoundingClientRect: () => ({ top, bottom }) });

const show = (children: ReactNode) =>
  render(
    <SafeAreaProvider initialMetrics={PHONE}>
      <ThemeProvider scheme="light">{children}</ThemeProvider>
    </SafeAreaProvider>,
  );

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

it("leaves no empty strip above the keyboard where the actions were", async () => {
  Object.assign(View.prototype, from(0, 780));
  await show(
    <BottomBar testID="bar">
      <View testID="action" />
    </BottomBar>,
  );
  expect(screen.getByTestId("action")).toBeTruthy();
  await says("keyboardDidShow", 500);
  expect(screen.queryByTestId("action")).toBeNull();
  const bar = screen.getByTestId("bar");
  const paddings = [bar, ...bar.children].map((view) => {
    const { style }: ViewProps = typeof view === "string" ? {} : view.props;
    const { paddingTop, paddingBottom } = StyleSheet.flatten(style) ?? {};
    return Number(paddingTop ?? 0) + Number(paddingBottom ?? 0);
  });
  expect(paddings).toEqual([280, 0]);
  await says("keyboardDidHide", 780);
  Reflect.deleteProperty(View.prototype, "getBoundingClientRect");
});

describe("a form", () => {
  const frames: FrameRequestCallback[] = [];
  const frame = () =>
    act(async () => {
      for (const run of frames.splice(0)) run(0);
    });
  type Field = NonNullable<ReturnType<typeof TextInput.State.currentlyFocusedInput>>;
  const fields: { reason?: Field; email?: Field } = {};
  const scrollTo = jest.fn();
  const inUse = jest.spyOn(TextInput.State, "currentlyFocusedInput");
  const tap = async (field: Field | undefined) => {
    if (field !== undefined) inUse.mockReturnValue(field);
    await fireEvent(screen.getByTestId("form"), "focus");
  };

  beforeEach(async () => {
    jest.spyOn(globalThis, "requestAnimationFrame").mockImplementation((run) => frames.push(run));
    inUse.mockReturnValue(undefined);
    const area = {
      contains: () => true,
      scrollTop: 40,
      getBoundingClientRect: () => ({ top: 0, bottom: 780 }),
    };
    await show(
      <FieldScroll
        testID="form"
        ref={(view) => {
          if (view !== null) Object.assign(view, { scrollTo, getNativeScrollRef: () => area });
        }}
      >
        <TextInput
          ref={(view) => {
            if (view !== null) fields.reason = Object.assign(view, from(200, 400));
          }}
        />
        <TextInput
          ref={(view) => {
            if (view !== null) fields.email = Object.assign(view, from(900, 950));
          }}
        />
      </FieldScroll>,
    );
    await fireEvent(screen.getByTestId("form"), "layout", { nativeEvent: {} });
    await frame();
    scrollTo.mockClear();
  });
  afterEach(() => says("keyboardDidHide", 780));

  it("leaves a tapped field in full view where it is, and shows what follows it once the keyboard comes", async () => {
    await tap(fields.reason);
    expect(scrollTo).not.toHaveBeenCalled();
    await says("keyboardDidShow", 480);
    await frame();
    expect(scrollTo).toHaveBeenCalledTimes(1);
  });

  it("stays where it is when a tap leaves a field out of sight for one in full view, also if the keyboard speaks first", async () => {
    await tap(fields.email);
    await says("keyboardDidShow", 480);
    await frame();
    scrollTo.mockClear();
    await says("keyboardDidShow", 440);
    await tap(fields.reason);
    await frame();
    expect(scrollTo).not.toHaveBeenCalled();
  });
});
