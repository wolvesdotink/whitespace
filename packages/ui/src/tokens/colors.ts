/**
 * Colour tokens. The UI is monochrome: warm greys from near black to off
 * white. Photos and videos supply the colour, so no token is an accent.
 *
 * Names say what a colour is for, not what hue it is. Both themes define the
 * same names, and a test checks that.
 */
export type ColorScheme = "light" | "dark";

export type Colors = {
  /** The background behind everything, edge to edge. */
  frame: string;
  /** A rounded surface that sits on the frame and holds content. */
  panel: string;
  /** Main text and icons, on the frame and on panels. */
  text: string;
  /** Secondary text, such as dates and counts, on the frame and on panels. */
  textMuted: string;
  /** Thin dividers and outlines. */
  hairline: string;
  /** Laid over a control while it is pressed. */
  pressed: string;
  /** A dark translucent layer for pills and controls over light photos. */
  scrimDark: string;
  /** Text and icons on `scrimDark`. */
  onScrimDark: string;
  /** A light translucent layer for pills and controls over dark photos. */
  scrimLight: string;
  /** Text and icons on `scrimLight`. */
  onScrimLight: string;
};

export type ColorName = keyof Colors;

// The scrims sit over photos, whose colours the theme does not control, so
// they are the same in both themes. Their opacity keeps text readable even over
// a white or a black photo. The contrast test checks both extremes.
const scrims = {
  scrimDark: "rgba(14, 14, 13, 0.62)",
  onScrimDark: "#F7F5F0",
  scrimLight: "rgba(247, 245, 240, 0.8)",
  onScrimLight: "#171614",
} as const;

export const palettes: Record<ColorScheme, Colors> = {
  light: {
    frame: "#E8E4DD",
    panel: "#F7F5F0",
    text: "#171614",
    textMuted: "#5C5852",
    hairline: "rgba(23, 22, 20, 0.12)",
    pressed: "rgba(23, 22, 20, 0.08)",
    ...scrims,
  },
  dark: {
    frame: "#0E0E0D",
    panel: "#1E1D1B",
    text: "#F4F1EB",
    textMuted: "#A6A199",
    hairline: "rgba(244, 241, 235, 0.14)",
    pressed: "rgba(244, 241, 235, 0.1)",
    ...scrims,
  },
};
