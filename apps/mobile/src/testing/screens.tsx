// Renders the account's screens with an account API of the test's choice,
// inside the providers the app gives them, on a 360 pt phone.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { useLocalSearchParams } from "expo-router";
import { renderRouter } from "expo-router/testing-library";
import type { ComponentType, ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Announcements } from "../components/Announcements";
import { AccountPage } from "../people/AccountPage";
import type { AccountApi } from "../session/controller";

export const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 47, right: 0, bottom: 34, left: 0 },
};

export type Look = { locale?: "en" | "de"; scheme?: "light" | "dark" };

/**
 * Renders `routes` at `url`. Each route is wrapped in the providers; the
 * account page and stand-ins for the tabs it leads to are added, so a test
 * can follow a link and see where it went.
 */
export async function renderScreens(
  api: AccountApi,
  routes: Record<string, ComponentType>,
  url = "/",
  { locale = "en", scheme = "light" }: Look = {},
) {
  const wrap =
    (Screen: ComponentType): ComponentType =>
    () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale={locale} messages={MESSAGES[locale]}>
          <ThemeProvider scheme={scheme}>
            <Screen />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    );
  const stand = (name: string) => () => <Text>{`${name} screen`}</Text>;
  const all: Record<string, ComponentType> = {
    profile: stand("profile"),
    explore: stand("explore"),
    create: stand("create"),
    followers: stand("followers"),
    following: stand("following"),
    "blocked-accounts": stand("blocked-accounts"),
    "u/[handle]": () => <AccountRoute api={api} />,
    ...routes,
  };
  // The announcements sit once over every screen, as in the app.
  const wrapper = ({ children }: { children: ReactNode }) => (
    <>
      {children}
      <IntlProvider locale={locale} messages={MESSAGES[locale]}>
        <Announcements api={api} />
      </IntlProvider>
    </>
  );
  return renderRouter(
    Object.fromEntries(Object.entries(all).map(([path, Screen]) => [path, wrap(Screen)])),
    { initialUrl: url, wrapper },
  );
}

function AccountRoute({ api }: { api: AccountApi }): ReactNode {
  const { handle, account } = useLocalSearchParams<{ handle: string; account?: string }>();
  return (
    <AccountPage
      key={`${handle}/${account ?? ""}`}
      api={api}
      handle={handle}
      {...(account !== undefined && { account })}
    />
  );
}
