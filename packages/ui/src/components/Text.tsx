import { createContext, useContext } from "react";
import { Text as NativeText, type TextProps as NativeTextProps, Platform } from "react-native";
import { useSpokenAlert } from "../accessibility";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import type { TextVariant } from "../tokens/typography";
import { Unseen } from "./Unseen";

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
  /**
   * Makes the text a heading of this level, 1 for the screen's title and 2
   * for the title of a part of it. The web build renders `h1` to `h3`;
   * iOS and Android know headings but no levels.
   */
  level?: 1 | 2 | 3;
  /**
   * A factor on the variant's size and line height, 1 by default: for text
   * that must fit a width it cannot wrap in, such as an amount. The system
   * font size still multiplies the result.
   */
  scale?: number;
  /**
   * What a screen reader reads in place of the text, for one that shows a
   * short form of it, such as "5 h" for a date. Already translated.
   */
  spoken?: string;
};

/**
 * The app's own messages in the language of its page. A `Text` that is one of
 * them, word for word, breaks a long word with the browser's hyphens. Any
 * other text can hold a name, a handle or a link, which take none.
 */
export const OwnWords = createContext<ReadonlySet<string>>(new Set());

/** From eleven letters on, as "advertising" has, with four before the hyphen and three after it: a short word goes to the next line whole. */
const HYPHENS: Record<string, unknown> = { hyphens: "auto", hyphenateLimitChars: "11 4 3" };

/**
 * Text in a style from the type scale, in the foreground colour of the
 * surface it sits on. It always follows the system font size: the props that
 * would stop it from growing are not accepted. With the role `alert` a
 * screen reader reads it out when it appears.
 */
export function Text({
  variant = "body",
  tone = "default",
  align = "auto",
  level,
  scale = 1,
  spoken,
  ...props
}: TextProps) {
  const theme = useTheme();
  const surface = useSurface();
  const type = theme.typeScale[variant];
  const own = useContext(OwnWords);
  const { children } = props;
  const isOwn = Platform.OS === "web" && typeof children === "string" && own.has(children);
  useSpokenAlert(
    props.role === "alert" && typeof props.children === "string" ? props.children : null,
  );
  const color =
    tone === "inverse"
      ? surface.background
      : tone === "default"
        ? surface.foreground
        : tone === "muted"
          ? surface.muted
          : theme.colors[tone];
  // React Native's types do not name `aria-level`, which react-native-web
  // reads to choose the element.
  const heading: Record<string, unknown> =
    level === undefined ? {} : { role: "heading", "aria-level": level };
  return (
    <NativeText
      {...props}
      {...heading}
      {...(spoken !== undefined && Platform.OS !== "web" && { accessibilityLabel: spoken })}
      style={{
        ...type,
        fontSize: type.fontSize * scale,
        lineHeight: type.lineHeight * scale,
        fontFamily: theme.fontFamily,
        color,
        textAlign: align,
        ...(isOwn && HYPHENS),
      }}
    >
      {spoken === undefined || Platform.OS !== "web" ? (
        children
      ) : (
        <>
          {/* No `aria-label`: a browser reads none on plain text. */}
          <NativeText aria-hidden>{children}</NativeText>
          <Unseen>{spoken}</Unseen>
        </>
      )}
    </NativeText>
  );
}
