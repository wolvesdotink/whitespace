import { useFonts } from "expo-font";
import { createContext, type ReactNode, useContext, useMemo, useState } from "react";
import { I18nManager, useColorScheme } from "react-native";
import { type ColorScheme, type Colors, palettes } from "../tokens/colors";
import {
  avatarSize,
  borderWidth,
  iconSize,
  layout,
  radius,
  space,
  storyRing,
  strokeWidth,
  touch,
} from "../tokens/scale";
import { typeface, typeScale } from "../tokens/typography";

export type Direction = "ltr" | "rtl";

export type Theme = {
  scheme: ColorScheme;
  colors: Colors;
  direction: Direction;
  /**
   * The family name to put in `fontFamily`, or `undefined` while the font
   * loads or when it failed to load. Text then uses the system font, so it
   * renders in every case.
   */
  fontFamily: string | undefined;
  space: typeof space;
  radius: typeof radius;
  touch: typeof touch;
  layout: typeof layout;
  iconSize: typeof iconSize;
  strokeWidth: typeof strokeWidth;
  typeScale: typeof typeScale;
  avatarSize: typeof avatarSize;
  storyRing: typeof storyRing;
  borderWidth: typeof borderWidth;
};

function buildTheme(
  scheme: ColorScheme,
  direction: Direction,
  fontFamily: string | undefined,
): Theme {
  return {
    scheme,
    colors: palettes[scheme],
    direction,
    fontFamily,
    space,
    radius,
    touch,
    layout,
    iconSize,
    strokeWidth,
    typeScale,
    avatarSize,
    storyRing,
    borderWidth,
  };
}

const ThemeContext = createContext<Theme | null>(null);

export type ThemeProviderProps = {
  children: ReactNode;
  /** Forces a colour scheme. Leave it out to follow the device setting. */
  scheme?: ColorScheme;
  /** Keep the current face when the opening reveals the screen. */
  lockFont?: boolean;
  /**
   * The layout direction of the locale the app shows. Icons that point, such
   * as back and forward, mirror in right to left. Defaults to the direction
   * React Native was started with.
   */
  direction?: Direction;
};

/**
 * Provides the design tokens to everything below it and loads the typeface.
 * It renders its children at once and does not wait for the font.
 */
export function ThemeProvider({ children, scheme, direction, lockFont }: ThemeProviderProps) {
  const device = useColorScheme();
  const resolvedScheme: ColorScheme = scheme ?? (device === "dark" ? "dark" : "light");
  const resolvedDirection: Direction = direction ?? (I18nManager.isRTL ? "rtl" : "ltr");
  const [fontLoaded] = useFonts([typeface]);
  const [lockedFace, setLockedFace] = useState<boolean>();
  if (lockFont && lockedFace === undefined) setLockedFace(fontLoaded);
  const fontFamily = (lockedFace ?? fontLoaded) ? typeface.fontFamily : undefined;
  const theme = useMemo(
    () => buildTheme(resolvedScheme, resolvedDirection, fontFamily),
    [resolvedScheme, resolvedDirection, fontFamily],
  );
  return <ThemeContext.Provider value={theme}>{children}</ThemeContext.Provider>;
}

/** Returns the current theme. Throws outside a `ThemeProvider`, so a missing provider shows at once. */
export function useTheme(): Theme {
  const theme = useContext(ThemeContext);
  if (theme === null) {
    throw new Error("useTheme needs a ThemeProvider above it.");
  }
  return theme;
}
