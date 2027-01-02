import "./intl-polyfills";

import {
  DEFAULT_LOCALE,
  directionOf,
  regionalLocale,
  resolveLocale,
  SUPPORTED_LOCALES,
} from "@whitespace/i18n/locale";
import { OwnWords } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { LocaleProvider } from "expo-router";
import { type ReactNode, useEffect, useMemo } from "react";
import { IntlProvider } from "react-intl";
import { Platform, StyleSheet, View } from "react-native";
import { useWords, type Words } from "./words";

/**
 * Picks the app locale from the device's preferred languages and provides
 * messages and layout direction to everything below it.
 *
 * Direction follows the locale the app shows, not the device setting. A device
 * set to Arabic sees the English fallback left to right until we ship Arabic.
 */
export function I18nProvider({ children }: { children: ReactNode }) {
  const preferred = useLocales().map((l) => l.languageTag);
  const words = useWords(resolveLocale(preferred, SUPPORTED_LOCALES, DEFAULT_LOCALE));
  // Until the web app has its first words, the launch screen stays.
  if (words === null) return null;
  return (
    <WithWords {...words} preferred={preferred}>
      {children}
    </WithWords>
  );
}

function WithWords({
  locale,
  messages,
  preferred,
  children,
}: Words & { preferred: readonly string[]; children: ReactNode }) {
  const direction = directionOf(locale);
  const own = useMemo(() => new Set(Object.values(messages)), [messages]);

  useEffect(() => {
    if (Platform.OS !== "web") return;
    document.documentElement.lang = locale;
    document.documentElement.dir = direction;
  }, [locale, direction]);

  return (
    <IntlProvider
      // Its region writes the dates and numbers: "23 December" in British English.
      locale={regionalLocale(preferred, locale)}
      defaultLocale={DEFAULT_LOCALE}
      messages={messages}
    >
      <LocaleProvider direction={direction}>
        <View testID="i18n-root" style={[styles.root, { direction }]}>
          <OwnWords value={own}>{children}</OwnWords>
        </View>
      </LocaleProvider>
    </IntlProvider>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
});
