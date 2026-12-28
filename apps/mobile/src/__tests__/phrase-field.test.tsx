// The field for the 24 words in a build that has the view which tells Android's
// keyboard of a secret. What the keyboard then gets shows only on a phone. In
// the other tests the view is missing, and the field takes the words there.

import { render, screen, within } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { IntlProvider } from "react-intl";
import { PhraseField } from "../onboarding/PhraseField";

jest.mock("expo", () => {
  const { View } = jest.requireActual("react-native");
  return {
    ...jest.requireActual("expo"),
    requireOptionalNativeModule: (name: string) =>
      name === "WhitespacePhraseKeyboard" ? {} : null,
    requireNativeView: (name: string) => (props: object) => <View {...props} testID={name} />,
  };
});

it("stands in the view that sets its type, and asks React Native for none", async () => {
  await render(
    <IntlProvider locale="en" messages={MESSAGES.en}>
      <ThemeProvider scheme="light">
        <PhraseField value="" onChangeText={() => {}} />
      </ThemeProvider>
    </IntlProvider>,
  );
  const field = within(screen.getByTestId("WhitespacePhraseKeyboard")).getByTestId("phrase");
  // A type of React Native can take away that the field holds text.
  expect(field.props).not.toHaveProperty("keyboardType");
});
