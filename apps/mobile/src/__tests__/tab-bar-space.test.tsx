// Runs the app's real tab navigator and tab bar, with a probe in place of the
// Explore screen that shows what useTabBarSpace returns.

import { TAB_BAR_MIN_CLEARANCE } from "@whitespace/ui";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

// ExpoRoot gives every screen zero insets under test. A phone with a home
// indicator has a bottom inset, so the hook sees one here, which shows that
// the space includes it.
// Named with a mock prefix, so Jest lets the hoisted factory read it.
const mockBottomInset = 34;
jest.mock("react-native-safe-area-context", () => ({
  ...jest.requireActual("react-native-safe-area-context"),
  useSafeAreaInsets: () => ({ top: 47, right: 0, bottom: mockBottomInset, left: 0 }),
}));

function Probe() {
  return <Text testID="space">{useTabBarSpace()}</Text>;
}

const space = () => Number((screen.getByTestId("space").props as { children: number }).children);

async function renderProbe() {
  await renderRouter({ ...ROUTES, "(tabs)/explore": Probe }, { initialUrl: "/explore" });
}

const layout = (height: number) =>
  act(async () => {
    fireEvent(screen.getByTestId("tab-bar"), "layout", {
      nativeEvent: { layout: { x: 0, y: 0, width: 360, height } },
    });
  });

describe("useTabBarSpace", () => {
  it("reserves the fallback bar's height from the first render, before it measures", async () => {
    await renderProbe();
    expect(space()).toBe(TAB_BAR_MIN_CLEARANCE + mockBottomInset);
  });

  it("takes the measured height once it is larger than the minimum", async () => {
    await renderProbe();
    const measured = TAB_BAR_MIN_CLEARANCE + mockBottomInset + 30;
    await layout(measured);
    expect(space()).toBe(measured);
  });

  it("keeps the minimum when a measurement comes in smaller", async () => {
    await renderProbe();
    await layout(10);
    expect(space()).toBe(TAB_BAR_MIN_CLEARANCE + mockBottomInset);
  });
});
