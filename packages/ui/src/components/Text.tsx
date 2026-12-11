import { Text as NativeText, type TextProps as NativeTextProps } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import type { TextVariant } from "../tokens/typography";

export type TextTone = "default" | "muted" | "onScrimDark" | "onScrimLight";

export type TextProps = Omit<
  NativeTextProps,
  "style" | "allowFontScaling" | "maxFontSizeMultiplier" | "adjustsFontSizeToFit"
> & {
  variant?: TextVariant;
  tone?: TextTone;
  align?: "auto" | "center";
};

const TONE_COLOR = {
  default: "text",
  muted: "textMuted",
  onScrimDark: "onScrimDark",
  onScrimLight: "onScrimLight",
} as const;

/**
 * Text in a style from the type scale. It always follows the system font
 * size: the props that would stop it from growing are not accepted.
 */
export function Text({ variant = "body", tone = "default", align = "auto", ...props }: TextProps) {
  const theme = useTheme();
  const scale = theme.typeScale[variant];
  return (
    <NativeText
      {...props}
      style={{
        ...scale,
        fontFamily: theme.fontFamily,
        color: theme.colors[TONE_COLOR[tone]],
        textAlign: align,
      }}
    />
  );
}
