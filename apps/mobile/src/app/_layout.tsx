import { ThemeProvider, useTheme } from "@whitespace/ui";
import { ThemeProvider as NavigationThemeProvider, Stack } from "expo-router";
import { useLocale } from "expo-router/react-navigation";
import { StatusBar } from "expo-status-bar";
import { useMemo } from "react";
import { I18nProvider } from "../i18n/I18nProvider";
import { navigationTheme, STATUS_BAR_STYLE } from "../theme/navigation";

const STACK_OPTIONS = { headerShown: false } as const;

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
 * Gives the screen backgrounds the colours of the frame, and the status bar
 * light content to match.
 *
 * The native navigation header is off. Its title does not grow with the
 * system font size on iOS, and its bar has a fixed height, so a title that
 * did grow would be cut off. Screens show their own headings with `Text`,
 * which always follows the system font size. A screen's `title` option still
 * names the browser tab on the web.
 */
function Navigation() {
  const { colors } = useTheme();
  const theme = useMemo(() => navigationTheme(colors), [colors]);
  return (
    <NavigationThemeProvider value={theme}>
      <StatusBar style={STATUS_BAR_STYLE} />
      <Stack screenOptions={STACK_OPTIONS} />
    </NavigationThemeProvider>
  );
}
