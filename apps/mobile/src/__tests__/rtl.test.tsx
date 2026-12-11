import { renderRouter, screen } from "expo-router/testing-library";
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

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "ar-XB" }],
}));

it("switches layout direction to right to left for an RTL locale", async () => {
  await renderRouter({ _layout: RootLayout, index: HomeScreen }, { initialUrl: "/" });
  expect(screen.getByText("‏Welcome to Whitespace‏")).toBeOnTheScreen();
  expect(screen.getByTestId("i18n-root")).toHaveStyle({ direction: "rtl" });
});
