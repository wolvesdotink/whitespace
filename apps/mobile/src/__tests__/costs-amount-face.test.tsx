// An amount on the cost page fitted in one face is fitted again in the
// other: the web font can arrive after the fallback face measured it.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { useFonts } from "expo-font";
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { useSyncExternalStore } from "react";
import { IntlProvider } from "react-intl";
import { type StyleProp, StyleSheet, type TextStyle } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { CostsScreen } from "../costs/CostsScreen";
import { readCostPage } from "../costs/months";
import { CostStore } from "../costs/store";
import { page, plainMonth } from "../testing/costs";
import { PHONE } from "../testing/screens";

jest.mock("expo-font", () => ({ ...jest.requireActual("expo-font"), useFonts: jest.fn() }));

/** Whether the web font has loaded, as `useFonts` reports it to every render. */
let loaded = false;
const listeners = new Set<() => void>();
jest.mocked(useFonts).mockImplementation(() => [
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => loaded,
  ),
  null,
]);

const layout = (width: number) => ({ nativeEvent: { layout: { x: 0, y: 0, width, height: 24 } } });

/** The font size an element is drawn at. */
const fontSize = (element: ReturnType<typeof screen.getByTestId>): number => {
  const { style }: { style?: StyleProp<TextStyle> } = element.props;
  const size = StyleSheet.flatten(style)?.fontSize;
  if (typeof size !== "number") throw new Error("no font size");
  return size;
};

it("fits an amount fitted in the fallback face again once the web font arrives", async () => {
  const store = new CostStore(async (before) =>
    readCostPage(page([plainMonth("2026-11", "123456789")]), before),
  );
  await renderRouter(
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => (
        <SafeAreaProvider initialMetrics={PHONE}>
          <IntlProvider locale="en" messages={MESSAGES.en}>
            <ThemeProvider scheme="light">
              <CostsScreen store={store} />
            </ThemeProvider>
          </IntlProvider>
        </SafeAreaProvider>
      ),
    },
    { initialUrl: "/" },
  );
  const categories = within(await screen.findByTestId("cost-month-2026-11")).getByLabelText(
    "Costs of November 2026 by category",
  );
  const name = within(categories).getByTestId("cost-name");
  const amount = () => within(categories).getByTestId("cost-amount");
  // The box the amount stands in, which reports the amount's layout, and
  // the row that box ends, which reports the column.
  const parentOf = (element: ReturnType<typeof amount>) => {
    const { parent } = element;
    if (parent === null) throw new Error("the element stands in nothing");
    return parent;
  };
  const box = () => parentOf(amount());
  const row = parentOf(box());

  // The row is 120 wide, and in the fallback face the amount is 100 wide: it fits.
  await fireEvent(row, "layout", layout(120));
  expect(amount()).not.toBeVisible();
  await fireEvent(box(), "layout", layout(100));
  expect(amount()).toBeVisible();
  expect(fontSize(amount())).toBe(fontSize(name));

  // The web font arrives. The amount starts over, unseen until it fits.
  await act(() => {
    loaded = true;
    for (const listener of listeners) listener();
  });
  expect(amount()).not.toBeVisible();
  // In the web font it is 150 wide, too wide for the row in body type: it
  // is set smaller, to fit.
  await fireEvent(box(), "layout", layout(150));
  expect(amount()).toBeVisible();
  expect(fontSize(amount())).toBeLessThan(fontSize(name));
});
