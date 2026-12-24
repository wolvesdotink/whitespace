// Renders the account's screens with an account API of the test's choice,
// inside the providers the app gives them, on a 360 pt phone.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { useLocalSearchParams } from "expo-router";
import { act, renderRouter, screen } from "expo-router/testing-library";
import type { ComponentType, ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { AppState, type AppStateStatus, type FlatListProps, Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Announcements } from "../components/Announcements";
import { PicturesContext } from "../page/PageAvatar";
import { AccountPage } from "../people/AccountPage";
import type { AccountApi } from "../session/controller";
import { picturesFor } from "../state/pictures";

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
            <PicturesContext value={picturesFor(api)}>
              <Screen />
            </PicturesContext>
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

/**
 * Tells the timeline `testID` that the rows `first` to `last` are on screen, as
 * its list does after a layout or a scroll: `shown` percent of each row, which
 * cover `covers` percent of the screen, for `ms`. Each rule of the list that
 * this meets hears of it.
 */
export async function showRows(
  testID: string,
  first: number,
  last: number,
  { shown = 1, covers = 1, ms = 0 } = {},
) {
  const { data, viewabilityConfigCallbackPairs: rules }: Partial<FlatListProps<unknown>> =
    screen.getByTestId(testID, { includeHiddenElements: true }).props;
  if (!rules) throw new Error("the list has no rule for what is on screen");
  const viewableItems = Array.from({ length: last - first + 1 }, (_, i) => {
    const index = first + i;
    return { index, item: data?.[index], key: String(index), isViewable: true };
  });
  await act(async () => {
    for (const { viewabilityConfig: rule, onViewableItemsChanged: tell } of rules) {
      const enough =
        shown >= (rule.itemVisiblePercentThreshold ?? 0) &&
        covers >= (rule.viewAreaCoveragePercentThreshold ?? 0);
      if (enough && ms >= (rule.minimumViewTime ?? 0)) tell?.({ viewableItems, changed: [] });
    }
  });
}

/** Tells everything that listens that the app went to the background or came back. `AppState.addEventListener` is a mock. */
export const turnApp = (to: AppStateStatus) =>
  act(async () => {
    for (const [, changed] of jest.mocked(AppState.addEventListener).mock.calls) changed(to);
  });
