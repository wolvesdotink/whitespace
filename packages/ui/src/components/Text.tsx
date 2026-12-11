import { Text as NativeText, type TextProps as NativeTextProps } from "react-native";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { TextVariant } from "../tokens/typography";

/**
 * `default` and `muted` follow the surface the text sits on. The scrim tones
 * are for text on a scrim, which is no surface of its own: only the caller
 * knows that it lies there.
 */
export type TextTone = "inverse" | "default" | "muted" | "onScrimDark" | "onScrimLight";

export type TextProps = Omit<
  NativeTextProps,
  "style" | "allowFontScaling" | "maxFontSizeMultiplier" | "adjustsFontSizeToFit"
> & {
  variant?: TextVariant;
  tone?: TextTone;
  align?: "auto" | "center";
};

/**
 * Text in a style from the type scale, in the foreground colour of the
 * surface it sits on. It always follows the system font size: the props that
 * would stop it from growing are not accepted.
 */
export function Text({ variant = "body", tone = "default", align = "auto", ...props }: TextProps) {
  const theme = useTheme();
  const surface = useSurface();
  const scale = theme.typeScale[variant];
  const color =
    tone === "inverse"
      ? surface.background
      : tone === "default"
        ? surface.foreground
        : tone === "muted"
          ? surface.muted
          : theme.colors[tone];
  return (
    <NativeText
      {...props}
      style={{
        ...scale,
        ...(variant === "eyebrow" && { textTransform: "uppercase" as const }),
        fontFamily: theme.fontFamily,
        color,
        textAlign: align,
      }}
    />
  );
}
