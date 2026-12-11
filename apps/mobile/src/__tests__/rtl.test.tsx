import type { Locale } from "expo-localization";
// The native module behind expo-localization. jest-expo replaces it with a
// mock that reports en-US and can emit events, so the real useLocales hook runs.
import ExpoLocalization from "expo-localization/build/ExpoLocalization";
import { useLocale } from "expo-router/react-navigation";
import { act, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";
import RootLayout from "../app/_layout";
import HomeScreen from "../app/index";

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
    { _layout: RootLayout, index: HomeWithNavigationDirection },
    { initialUrl: "/" },
  );
  expect(screen.getByText("Welcome to Whitespace")).toBeOnTheScreen();
  expectDirection("ltr");

  await changeDeviceLocale("ar-XB");
  expect(screen.getByText("‏Welcome to Whitespace‏")).toBeOnTheScreen();
  expectDirection("rtl");

  await changeDeviceLocale("en-US");
  expect(screen.getByText("Welcome to Whitespace")).toBeOnTheScreen();
  expectDirection("ltr");
});
