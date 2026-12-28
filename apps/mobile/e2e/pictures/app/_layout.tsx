// The root of the build that the picture comparison draws. Its router root is
// this folder (app.config.js), so nothing here is in the app that ships.

import { type Locale, MESSAGES } from "@whitespace/i18n";
import {
  type ColorScheme,
  type Direction,
  OwnWords,
  ThemeProvider,
  useTheme,
} from "@whitespace/ui";
import { LocaleProvider, Slot, useGlobalSearchParams } from "expo-router";
import { useEffect, useMemo } from "react";
import { IntlProvider } from "react-intl";
import { View } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";

export default function PicturesLayout() {
  const params = useGlobalSearchParams<{
    locale: Locale;
    scheme: ColorScheme;
    direction: Direction;
  }>();
  const { locale = "en", scheme = "light", direction = "ltr" } = params;
  useEffect(() => {
    document.getElementById("launch")?.remove();
    document.documentElement.lang = locale;
    document.documentElement.dir = direction;
  }, [locale, direction]);
  const own = useMemo(() => new Set(Object.values(MESSAGES[locale])), [locale]);
  return (
    <SafeAreaProvider>
      <IntlProvider locale={locale} messages={MESSAGES[locale]}>
        <LocaleProvider direction={direction}>
          <View style={{ flex: 1, direction }}>
            <ThemeProvider scheme={scheme} direction={direction}>
              <OwnWords value={own}>
                <Frame />
              </OwnWords>
            </ThemeProvider>
          </View>
        </LocaleProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
}

function Frame() {
  const { colors } = useTheme();
  return (
    <View style={{ flex: 1, backgroundColor: colors.frame }}>
      <Slot />
    </View>
  );
}
