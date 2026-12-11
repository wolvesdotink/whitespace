import { Logo, logoSize, Opening, ThemeProvider, useTheme } from "@whitespace/ui";
import { ThemeProvider as NavigationThemeProvider, Stack } from "expo-router";
import { useLocale } from "expo-router/react-navigation";
import * as SplashScreen from "expo-splash-screen";
import { StatusBar } from "expo-status-bar";
import { useCallback, useEffect, useMemo, useState } from "react";
import { AccessibilityInfo, AppState, Platform, View } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { I18nProvider } from "../i18n/I18nProvider";
import { navigationTheme, STATUS_BAR_STYLE } from "../theme/navigation";

// If the native module refuses, the splash hides on its own and startup
// goes on.
SplashScreen.preventAutoHideAsync().catch(() => {});
SplashScreen.setOptions({ duration: 0, fade: false });

// The browser runs the deferred entry scripts after parsing the document.
// Native reports the bundle start on the same clock as performance.now().
const timing = performance as Performance & {
  rnStartupTiming?: { executeJavaScriptBundleEntryPointStart?: number | null };
};
const started =
  Platform.OS === "web"
    ? (timing.getEntriesByType?.("navigation")[0] as PerformanceNavigationTiming | undefined)
        ?.domInteractive
    : timing.rnStartupTiming?.executeJavaScriptBundleEntryPointStart;
const deadline = (started ?? performance.now()) + 850;

// True once this JS runtime has shown or abandoned its opening, so a root
// the router mounts again never plays it twice. A root that skips the opening
// hides the launch screen itself, so the flag cannot strand it.
let launched = false;
let launchScreenHidden = false;

/** Removes the static launch screen. Safe to call any number of times. */
function hideLaunchScreen() {
  if (launchScreenHidden) return;
  launchScreenHidden = true;
  if (Platform.OS === "web") document.getElementById("launch")?.remove();
  else SplashScreen.hide();
}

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
  const [opening, setOpening] = useState(() => !launched);
  const [reduced, setReduced] = useState<boolean>();
  const [visible, setVisible] = useState(!opening);
  const reveal = useCallback(() => setVisible(true), []);
  // Safe to call more than once and from any path.
  const finish = useCallback(() => {
    hideLaunchScreen();
    reveal();
    setOpening(false);
  }, [reveal]);

  useEffect(() => {
    if (!opening) {
      hideLaunchScreen();
      return;
    }
    launched = true;
    // Uncover the app at the deadline even if the overlay never lays out or
    // its animation never ends.
    const timeout = setTimeout(finish, Math.max(0, deadline - performance.now()));
    // React Native Web maps this to prefers-reduced-motion. If the system
    // cannot answer promptly, use the stationary fade.
    const fallback = setTimeout(() => setReduced(true), 80);
    void AccessibilityInfo.isReduceMotionEnabled().then(
      (value) => {
        clearTimeout(fallback);
        setReduced((previous) => previous ?? value);
      },
      () => setReduced(true),
    );
    const subscription = AppState.addEventListener("change", (state) => {
      if (state === "background") finish();
    });
    if (Platform.OS === "web") document.addEventListener("pointerdown", finish, true);
    return () => {
      clearTimeout(timeout);
      clearTimeout(fallback);
      subscription.remove();
      if (Platform.OS === "web") document.removeEventListener("pointerdown", finish, true);
    };
  }, [finish, opening]);

  return (
    <ThemeProvider direction={direction} lockFont={visible}>
      <View
        style={{ flex: 1 }}
        onStartShouldSetResponderCapture={() => {
          if (opening) finish();
          return false;
        }}
      >
        {/* Router supplies real insets on native and zeroes on web. */}
        {Platform.OS === "web" ? (
          <SafeAreaProvider>
            <Navigation />
          </SafeAreaProvider>
        ) : (
          <Navigation />
        )}
        {opening && (
          <Opening
            deadline={deadline}
            reducedMotion={reduced}
            onReady={hideLaunchScreen}
            onReveal={reveal}
            onDone={finish}
          >
            <Logo width={logoSize.opening} color="onFrame" />
          </Opening>
        )}
      </View>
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
