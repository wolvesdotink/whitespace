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
import { useEffect, useMemo, useState } from "react";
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

/**
 * Draws the board once both weights of the typeface are there. The app shows
 * its text in another face until then, in which a board has another height.
 */
function Frame() {
  const { colors, fontFamily } = useTheme();
  const [hasTypeface, setHasTypeface] = useState(false);
  useEffect(() => {
    if (fontFamily === undefined) return;
    // The browser itself loads a weight only when the first text shows in it.
    Promise.all(Array.from(document.fonts, (face) => face.load())).then(() => setHasTypeface(true));
  }, [fontFamily]);
  return <View style={{ flex: 1, backgroundColor: colors.frame }}>{hasTypeface && <Slot />}</View>;
}
