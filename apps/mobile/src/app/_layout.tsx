import { ThemeProvider, useTheme } from "@whitespace/ui";
import { ThemeProvider as NavigationThemeProvider, Stack } from "expo-router";
import { useLocale } from "expo-router/react-navigation";
import { StatusBar } from "expo-status-bar";
import { useMemo } from "react";
import { I18nProvider } from "../i18n/I18nProvider";
import { navigationTheme, STATUS_BAR_STYLE } from "../theme/navigation";

export default function RootLayout() {
  return (
    <I18nProvider>
      <ThemedApp />
    </I18nProvider>
  );
}

/**
 * Provides the design system. It follows the system's light or dark setting
 * and the direction of the locale the app shows.
 */
function ThemedApp() {
  const { direction } = useLocale();
  return (
    <ThemeProvider direction={direction}>
      <Navigation />
    </ThemeProvider>
  );
}

/**
 * Gives the navigation header and screen backgrounds the colours of the
 * frame, and the status bar light content to match.
 */
function Navigation() {
  const { colors, fontFamily, typeScale } = useTheme();
  const theme = useMemo(() => navigationTheme(colors), [colors]);
  return (
    <NavigationThemeProvider value={theme}>
      <StatusBar style={STATUS_BAR_STYLE} />
      <Stack
        screenOptions={{
          headerShadowVisible: false,
          headerTitleStyle: {
            fontSize: typeScale.label.fontSize,
            fontWeight: typeScale.label.fontWeight,
            ...(fontFamily !== undefined && { fontFamily }),
          },
        }}
      />
    </NavigationThemeProvider>
  );
}
