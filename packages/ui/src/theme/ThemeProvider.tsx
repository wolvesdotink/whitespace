import { isLoaded, useFonts } from "expo-font";
import { createContext, type ReactNode, useContext, useEffect, useMemo } from "react";
import { I18nManager, useColorScheme } from "react-native";
import { type ColorScheme, type Colors, palettes } from "../tokens/colors";
import {
  avatarSize,
  borderWidth,
  iconSize,
  layout,
  radius,
  rowTile,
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
  rowTile: typeof rowTile;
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
    rowTile,
  };
}

const ThemeContext = createContext<Theme | null>(null);

/** The app's own theme, below a `Stage`. */
const HouseContext = createContext<Theme | null>(null);

// Whether the typeface had loaded when the app first locked the face. Kept
// for the runtime, so a root the router mounts again keeps the same face.
let lockedFace: boolean | undefined;

export type ThemeProviderProps = {
  children: ReactNode;
  /** Forces a colour scheme. Leave it out to follow the device setting. */
  scheme?: ColorScheme;
  /**
   * Keep the face that shows when this first turns true, for the rest of the
   * JS runtime, so a font that arrives after the reveal never reflows visible
   * text, not even in a provider mounted later.
   */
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
  const [fetched] = useFonts([typeface]);
  // The iPhone app has the typeface built in, listed by the name of a face.
  const fontLoaded = fetched || isLoaded("HankenGrotesk-Regular");
  const face = lockFont ? (lockedFace ?? fontLoaded) : fontLoaded;
  // Record the choice when it reaches the screen. A render React abandons
  // must not decide the face for the runtime.
  useEffect(() => {
    if (lockFont && lockedFace === undefined) lockedFace = face;
  }, [face, lockFont]);
  const fontFamily = face ? typeface.fontFamily : undefined;
  const theme = useMemo(
    () => buildTheme(resolvedScheme, resolvedDirection, fontFamily),
    [resolvedScheme, resolvedDirection, fontFamily],
  );
  return <ThemeContext.Provider value={theme}>{children}</ThemeContext.Provider>;
}

/**
 * Draws what is below it in the dark theme, whatever the app shows: a dark
 * room for one photo, story or camera at a time, where nothing light stands
 * beside the picture.
 */
export function Stage({ children }: { children: ReactNode }) {
  const house = useTheme();
  const { direction, fontFamily } = house;
  const dark = useMemo(() => buildTheme("dark", direction, fontFamily), [direction, fontFamily]);
  return (
    <HouseContext.Provider value={house}>
      <ThemeContext.Provider value={dark}>{children}</ThemeContext.Provider>
    </HouseContext.Provider>
  );
}

/**
 * Draws a card on a `Stage` in the app's own theme, light by day: a sheet of
 * writing, which has no picture that the light would spoil. Anywhere else it
 * changes nothing.
 */
export function OffStage({ children }: { children: ReactNode }) {
  const here = useTheme();
  const house = useContext(HouseContext) ?? here;
  return <ThemeContext.Provider value={house}>{children}</ThemeContext.Provider>;
}

/** Returns the current theme. Throws outside a `ThemeProvider`, so a missing provider shows at once. */
export function useTheme(): Theme {
  const theme = useContext(ThemeContext);
  if (theme === null) {
    throw new Error("useTheme needs a ThemeProvider above it.");
  }
  return theme;
}
