import type { Locale } from "expo-localization";
// The native module behind expo-localization. jest-expo replaces it with a
// mock that reports en-US and can emit events, so the real useLocales hook runs.
import ExpoLocalization from "expo-localization/build/ExpoLocalization";
import { useLocale } from "expo-router/react-navigation";
import { act, renderRouter, screen } from "expo-router/testing-library";
import { Platform, Text } from "react-native";
import HomeScreen from "../app/(tabs)/index";
import { ROUTES } from "../testing/routes";

// ar-XB is the standard RTL pseudo-locale. It exists only in this test: we do
// not ship an RTL language until it is translated. Its messages are the English
// ones wrapped in right-to-left marks.
jest.mock("@whitespace/i18n", () => {
  const actual = jest.requireActual("@whitespace/i18n");
  const pseudo = Object.fromEntries(
    Object.entries(actual.MESSAGES.en as Record<string, string>).map(([id, text]) => [
      id,
      `‏${text}‏`,
    ]),
  );
  return { ...actual, MESSAGES: { ...actual.MESSAGES, "ar-XB": pseudo } };
});
jest.mock("@whitespace/i18n/locale", () => {
  const actual = jest.requireActual("@whitespace/i18n/locale");
  return { ...actual, SUPPORTED_LOCALES: [...actual.SUPPORTED_LOCALES, "ar-XB"] };
});

// The types describe the web module, which has no events.
const nativeModule = ExpoLocalization as unknown as {
  getLocales: () => Locale[];
  emit: (event: "onLocaleSettingsChanged") => void;
};
const getLocales = jest.mocked(nativeModule.getLocales);

const [deviceLocale] = getLocales() as [Locale];

function setDeviceLocale(languageTag: string) {
  getLocales.mockReturnValue([{ ...deviceLocale, languageTag }]);
}

/** Changes the device language the way the OS does: new locales, then an event. */
async function changeDeviceLocale(languageTag: string) {
  setDeviceLocale(languageTag);
  await act(async () => nativeModule.emit("onLocaleSettingsChanged"));
}

/** The home screen, plus the direction the navigation layer sees. */
function HomeWithNavigationDirection() {
  const { direction } = useLocale();
  return (
    <>
      <HomeScreen />
      <Text testID="navigation-direction">{direction}</Text>
    </>
  );
}

function expectDirection(direction: "ltr" | "rtl") {
  expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction });
  expect(screen.getByTestId("navigation-direction")).toHaveTextContent(direction);
}

it("follows the device locale into and out of right to left", async () => {
  setDeviceLocale("en-US");
  await renderRouter(
    { ...ROUTES, "(tabs)/index": HomeWithNavigationDirection },
    { initialUrl: "/" },
  );
  expect(screen.getByText("This build is not connected to Whitespace")).toBeOnTheScreen();
  expectDirection("ltr");

  await changeDeviceLocale("ar-XB");
  expect(screen.getByText("‏This build is not connected to Whitespace‏")).toBeOnTheScreen();
  expectDirection("rtl");

  await changeDeviceLocale("en-US");
  expect(screen.getByText("This build is not connected to Whitespace")).toBeOnTheScreen();
  expectDirection("ltr");
});

it("keeps the tabs in reading order in right to left, so the row mirrors", async () => {
  // On Android the tabs are named by their labels alone, which keeps the
  // pseudo-locale's marks simple to read here.
  const platform = jest.replaceProperty(Platform, "OS", "android");
  setDeviceLocale("ar-XB");
  await renderRouter(ROUTES, { initialUrl: "/" });
  const names = screen
    .getAllByRole("tab")
    .map((tab) => (tab.props as { accessibilityLabel?: string }).accessibilityLabel);
  expect(names).toEqual(["‏Home‏", "‏Explore‏", "‏Profile‏", "‏Create‏"]);
  expect(screen.getByTestId("tab-bar-list")).toHaveStyle({ flexDirection: "row" });
  expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "rtl" });
  setDeviceLocale("en-US");
  platform.restore();
});
