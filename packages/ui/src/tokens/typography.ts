import { HankenGrotesk_400Regular } from "@expo-google-fonts/hanken-grotesk/400Regular";
import { HankenGrotesk_500Medium } from "@expo-google-fonts/hanken-grotesk/500Medium";
import { HankenGrotesk_600SemiBold } from "@expo-google-fonts/hanken-grotesk/600SemiBold";
import type { FontFamilyDefinition } from "expo-font";

/**
 * The one typeface of the app: Hanken Grotesk, under the SIL Open Font
 * Licence. To use another family, replace the three imports above and the
 * file references below with the same weights from another
 * `@expo-google-fonts/*` package. Nothing else names the family.
 *
 * The faces are imported one weight at a time, so the bundle carries three
 * font files and not all eighteen of the package.
 */
export const typeface = {
  fontFamily: "Hanken Grotesk",
  fontDefinitions: [
    { path: HankenGrotesk_400Regular, weight: 400 },
    { path: HankenGrotesk_500Medium, weight: 500 },
    { path: HankenGrotesk_600SemiBold, weight: 600 },
  ],
} as const satisfies FontFamilyDefinition;

export const fontWeight = {
  regular: "400",
  medium: "500",
  semibold: "600",
} as const;

type TextStyleToken = {
  fontSize: number;
  lineHeight: number;
  letterSpacing: number;
  fontWeight: (typeof fontWeight)[keyof typeof fontWeight];
};

/**
 * The type scale, for a 360 pt wide screen at the default text size. The
 * system font scale multiplies every size, so text grows with the user's
 * setting.
 */
export const typeScale = {
  /** Short text posts and other text that carries a screen on its own. */
  display: { fontSize: 34, lineHeight: 40, letterSpacing: -0.9, fontWeight: fontWeight.regular },
  /** Screen and section titles. */
  title: { fontSize: 24, lineHeight: 30, letterSpacing: -0.5, fontWeight: fontWeight.medium },
  /** Running text. */
  body: { fontSize: 17, lineHeight: 24, letterSpacing: 0, fontWeight: fontWeight.regular },
  /** Buttons, pills and other controls. */
  label: { fontSize: 14, lineHeight: 19, letterSpacing: 0, fontWeight: fontWeight.medium },
  eyebrow: { fontSize: 11, lineHeight: 16, letterSpacing: 1.2, fontWeight: fontWeight.semibold },
  /** Dates, counts and other small print. */
  caption: { fontSize: 13, lineHeight: 18, letterSpacing: 0.1, fontWeight: fontWeight.regular },
} as const satisfies Record<string, TextStyleToken>;

export type TextVariant = keyof typeof typeScale;
