import "./intl-polyfills";

import {
  DEFAULT_LOCALE,
  directionOf,
  type Locale,
  MESSAGES,
  resolveLocale,
} from "@whitespace/i18n";
import { useLocales } from "expo-localization";
import { LocaleProvider } from "expo-router";
import { type ReactNode, useEffect } from "react";
import { IntlProvider } from "react-intl";
import { Platform, StyleSheet, View } from "react-native";

/**
 * Picks the app locale from the device's preferred languages and provides
 * messages and layout direction to everything below it.
 *
 * Direction follows the locale the app shows, not the device setting. A device
 * set to Arabic sees the English fallback left to right until we ship Arabic.
 */
export function I18nProvider({ children }: { children: ReactNode }) {
  const deviceLocales = useLocales();
  // The keys of MESSAGES are the locales we ship. Tests may add a pseudo-locale.
  const available = Object.keys(MESSAGES) as Locale[];
  const locale = resolveLocale(
    deviceLocales.map((l) => l.languageTag),
    available,
    DEFAULT_LOCALE,
  );
  const direction = directionOf(locale);

  useEffect(() => {
    if (Platform.OS !== "web") return;
    document.documentElement.lang = locale;
    document.documentElement.dir = direction;
  }, [locale, direction]);

  return (
    <IntlProvider
      locale={locale}
      defaultLocale={DEFAULT_LOCALE}
      // English fills any gap, so a missing translation never shows a raw id.
      messages={{ ...MESSAGES[DEFAULT_LOCALE], ...MESSAGES[locale] }}
    >
      <LocaleProvider direction={direction}>
        <View testID="i18n-root" style={[styles.root, { direction }]}>
          {children}
        </View>
      </LocaleProvider>
    </IntlProvider>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
});
