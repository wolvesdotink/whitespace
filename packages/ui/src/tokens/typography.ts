import { HankenGrotesk_400Regular } from "@expo-google-fonts/hanken-grotesk/400Regular";
import { HankenGrotesk_500Medium } from "@expo-google-fonts/hanken-grotesk/500Medium";
import type { FontFamilyDefinition } from "expo-font";

/**
 * The one typeface of the app: Hanken Grotesk, under the SIL Open Font
 * Licence. To use another family, replace the two imports above and the
 * file references below with the same weights from another
 * `@expo-google-fonts/*` package. Nothing else names the family.
 *
 * The faces are imported one weight at a time, so the bundle carries two
 * font files and not all eighteen of the package. Regular sets reading text
 * and display type, medium sets titles and controls. Two weights are enough.
 */
export const typeface = {
  fontFamily: "Hanken Grotesk",
  fontDefinitions: [
    { path: HankenGrotesk_400Regular, weight: 400 },
    { path: HankenGrotesk_500Medium, weight: 500 },
  ],
} as const satisfies FontFamilyDefinition;

export const fontWeight = {
  regular: "400",
  medium: "500",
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
  /** The name of a screen or of a page, at its top. */
  headline: { fontSize: 28, lineHeight: 34, letterSpacing: -0.7, fontWeight: fontWeight.medium },
  /** Titles of sections and cards. */
  title: { fontSize: 22, lineHeight: 28, letterSpacing: -0.4, fontWeight: fontWeight.medium },
  /** Running text. */
  body: { fontSize: 17, lineHeight: 24, letterSpacing: 0, fontWeight: fontWeight.regular },
  /** Buttons, pills and other controls. */
  label: { fontSize: 15, lineHeight: 20, letterSpacing: 0, fontWeight: fontWeight.medium },
  /** Dates, counts and other small print. */
  caption: { fontSize: 13, lineHeight: 18, letterSpacing: 0.1, fontWeight: fontWeight.regular },
} as const satisfies Record<string, TextStyleToken>;

export type TextVariant = keyof typeof typeScale;
