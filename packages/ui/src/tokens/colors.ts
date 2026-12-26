/**
 * Colour tokens. The UI is monochrome: warm greys from near black to off
 * white. Photos and videos supply the colour, so no token is an accent.
 *
 * The look is a near-black frame with rounded panels on it. In the light theme
 * the panels are warm off white, in the dark theme they are dark grey, so no
 * large light surface remains at night. The frame is the same in both.
 *
 * Each surface has its own foreground colours, named `on` plus the surface.
 * Components learn which surface they sit on from `SurfaceProvider` and pick
 * the matching colours themselves. Both themes define the same names, and the
 * `Colors` type checks that.
 */
export type ColorScheme = "light" | "dark";

export type Colors = {
  /** The background behind everything, edge to edge. */
  frame: string;
  /** Main text and icons on the frame. */
  onFrame: string;
  /** Secondary text, such as dates and counts, on the frame. */
  onFrameMuted: string;
  /** Thin dividers and outlines on the frame. */
  frameHairline: string;
  /** Laid over a control on the frame while it is pressed. */
  framePressed: string;
  /** A rounded surface that sits on the frame and holds content. */
  panel: string;
  /** Main text and icons on a panel. */
  onPanel: string;
  /** Secondary text on a panel. */
  onPanelMuted: string;
  /** Thin dividers and outlines on a panel. */
  panelHairline: string;
  /** Laid over a control on a panel while it is pressed. */
  panelPressed: string;
  /** A dark translucent layer for pills and controls over light photos. */
  scrimDark: string;
  /** Text and icons on `scrimDark`. */
  onScrimDark: string;
  /** A light translucent layer for pills and controls over dark photos. */
  scrimLight: string;
  /** Text and icons on `scrimLight`. */
  onScrimLight: string;
  /**
   * The tint of Liquid Glass on iOS, the panel colour made translucent. Glass
   * floats over photos of any colour, so the tint is strong enough that the
   * panel's foreground colours stay readable on it over a white or a black
   * photo. The contrast test checks both extremes.
   */
  glassTint: string;
  /**
   * The shadow under chrome that floats over content without Liquid Glass,
   * so a panel-coloured bar stays apart from a panel scrolling under it.
   */
  floatShadow: string;
};

export type ColorName = keyof Colors;

/** A surface that content sits on. Each one has its own foreground colours. */
export type Surface = "frame" | "panel";

/** The colour roles every surface has. */
export type SurfaceRoles = {
  background: ColorName;
  foreground: ColorName;
  muted: ColorName;
  hairline: ColorName;
  pressed: ColorName;
};

/** Which token fills each role on each surface. */
export const SURFACES: Record<Surface, SurfaceRoles> = {
  frame: {
    background: "frame",
    foreground: "onFrame",
    muted: "onFrameMuted",
    hairline: "frameHairline",
    pressed: "framePressed",
  },
  panel: {
    background: "panel",
    foreground: "onPanel",
    muted: "onPanelMuted",
    hairline: "panelHairline",
    pressed: "panelPressed",
  },
};

// The frame is near black in both themes, so its colours are shared.
const frame = {
  frame: "#0E0E0D",
  onFrame: "#F4F1EB",
  onFrameMuted: "#A6A199",
  frameHairline: "rgba(244, 241, 235, 0.14)",
  framePressed: "rgba(244, 241, 235, 0.1)",
} as const;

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
    ...frame,
    panel: "#F3F0EA",
    onPanel: "#171614",
    onPanelMuted: "#5C5852",
    panelHairline: "rgba(23, 22, 20, 0.12)",
    panelPressed: "rgba(23, 22, 20, 0.08)",
    glassTint: "rgba(243, 240, 234, 0.7)",
    floatShadow: "rgba(14, 14, 13, 0.24)",
    ...scrims,
  },
  dark: {
    ...frame,
    // A shade lighter than on the frame, so text keeps about the same contrast
    // on the lighter panel.
    panel: "#1E1D1B",
    onPanel: "#F7F5F0",
    onPanelMuted: "#B0ABA3",
    panelHairline: "rgba(247, 245, 240, 0.14)",
    panelPressed: "rgba(247, 245, 240, 0.1)",
    glassTint: "rgba(30, 29, 27, 0.7)",
    floatShadow: "rgba(0, 0, 0, 0.5)",
    ...scrims,
  },
};
