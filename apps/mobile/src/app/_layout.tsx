import { ThemeProvider, useTheme } from "@whitespace/ui";
import {
  DarkTheme,
  DefaultTheme,
  ThemeProvider as NavigationThemeProvider,
  Stack,
} from "expo-router";
import { useLocale } from "expo-router/react-navigation";
import { StatusBar } from "expo-status-bar";
import { useMemo } from "react";
import { I18nProvider } from "../i18n/I18nProvider";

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

/** Gives the navigation header and screen backgrounds the colours of the design system. */
function Navigation() {
  const { scheme, colors, fontFamily, typeScale } = useTheme();
  const navigationTheme = useMemo(() => {
    const base = scheme === "dark" ? DarkTheme : DefaultTheme;
    return {
      ...base,
      colors: {
        ...base.colors,
        primary: colors.text,
        background: colors.frame,
        card: colors.frame,
        text: colors.text,
        border: colors.hairline,
        notification: colors.text,
      },
    };
  }, [scheme, colors]);
  return (
    <NavigationThemeProvider value={navigationTheme}>
      <StatusBar style="auto" />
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
