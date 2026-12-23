// How a screen shares its height with its actions, on made-up measures: Jest lays nothing out.

import { fireEvent, render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@whitespace/ui";
import { createRef } from "react";
import { IntlProvider } from "react-intl";
import { Keyboard, ScrollView, TextInput, View } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ActionScreen } from "../components/ActionScreen";
import type { Scroller } from "../components/keyboard";
import { Confirm } from "../onboarding/Confirm";
import { PHONE } from "../testing/screens";

const toEnd = jest.fn();
const scrollTo = jest.fn();
const inUse = jest.spyOn(TextInput.State, "currentlyFocusedInput");
const text = jest.spyOn(
  jest.requireActual<typeof import("react-native")>("react-native"),
  "useWindowDimensions",
);
const area = {
  scrollTop: 0,
  contains: () => true,
  getBoundingClientRect: () => ({ top: 0, bottom: 780 }),
};
const given = createRef<Scroller>();
const App = () => (
  <SafeAreaProvider initialMetrics={PHONE}>
    <IntlProvider locale="en">
      <ThemeProvider scheme="light">
        <ActionScreen testID="screen" actions={<View testID="action" />} scroll={{ ref: given }}>
          <TextInput testID="field" />
        </ActionScreen>
      </ThemeProvider>
    </IntlProvider>
  </SafeAreaProvider>
);
const scrollers = () =>
  screen.getByTestId("screen").queryAll((view) => "contentContainerStyle" in view.props);
/** The new height of what a scroller holds: 1 is the content, 2 the actions. */
const grow = async (index: number, height: number) => {
  const scroller = scrollers()[index];
  if (scroller !== undefined) await fireEvent(scroller, "contentSizeChange", 360, height);
};
const isPage = () => scrollers()[0]?.props["scrollEnabled"];
const touch = (id: string) => fireEvent(screen.getByTestId(id), "touchStart");
const textSize = (fontScale: number) =>
  text.mockReturnValue({ ...PHONE.frame, scale: 3, fontScale });

beforeEach(async () => {
  jest.clearAllMocks();
  textSize(1);
  inUse.mockReturnValue(undefined);
  Object.assign(View.prototype, { getBoundingClientRect: () => ({ bottom: 780 }) });
  Object.assign(ScrollView.prototype, {
    scrollTo,
    scrollToEnd: toEnd,
    getNativeScrollRef: () => area,
  });
  await render(<App />);
  await fireEvent(screen.getByTestId("screen"), "layout", {
    nativeEvent: { layout: { height: 780 } },
  });
  await grow(1, 1200);
  await grow(2, 100);
  expect(isPage()).toBe(false);
});

it("shows what the person pressed when it grows, as the screen becomes one page and on one that is", async () => {
  const { current: content } = given;
  expect(content).not.toBeNull();
  await touch("action");
  await grow(2, 700);
  expect(isPage()).toBe(true);
  // A screen that scrolls by itself, as a conversation does, has the scroller of the page now.
  expect(given.current).not.toBe(content);
  expect(toEnd).toHaveBeenCalledTimes(1);
  await grow(2, 900);
  expect(toEnd).toHaveBeenCalledTimes(2);
});

it("leaves a person who is in the content there when the actions grow", async () => {
  await touch("action");
  await touch("field");
  await grow(2, 700);
  // The keyboard stays for the field while a finger is on the actions.
  await touch("action");
  inUse.mockReturnValue(Object.assign(Object.create(null), area));
  await grow(2, 900);
  expect(isPage()).toBe(true);
  expect(toEnd).not.toHaveBeenCalled();
});

it("keeps the content's place as it becomes one page with a new text size, and a bar again", async () => {
  await grow(2, 500);
  area.scrollTop = 300;
  textSize(3);
  await screen.rerender(<App />);
  expect(isPage()).toBe(true);
  expect(scrollTo.mock.calls).toEqual([[{ y: 0, animated: false }], [{ y: 300, animated: false }]]);
  scrollTo.mockClear();
  // At its end the page is further down than the content alone can be.
  area.scrollTop = 1500;
  textSize(1);
  await screen.rerender(<App />);
  expect(isPage()).toBe(false);
  expect(scrollTo.mock.calls).toEqual([[{ y: 0, animated: false }], [{ y: 920, animated: false }]]);
});

it("puts the keyboard away for a question, so the question counts and not the field in use", async () => {
  const away = jest.spyOn(Keyboard, "dismiss");
  await render(
    <ThemeProvider scheme="light">
      <Confirm question="?" confirmLabel="a" cancelLabel="b" onConfirm={toEnd} onCancel={toEnd} />
    </ThemeProvider>,
  );
  expect(away).toHaveBeenCalledTimes(1);
});
