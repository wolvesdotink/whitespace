import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useColorScheme } from "react-native";
import { I18nProvider } from "../i18n/I18nProvider";

export default function RootLayout() {
  // Follows the system appearance. The design system replaces these themes later.
  const scheme = useColorScheme();
  return (
    <I18nProvider>
      <ThemeProvider value={scheme === "dark" ? DarkTheme : DefaultTheme}>
        <StatusBar style="auto" />
        <Stack />
      </ThemeProvider>
    </I18nProvider>
  );
}
