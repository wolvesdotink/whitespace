/**
 * Colour tokens. The UI is monochrome: warm greys from near black to white.
 * Photos and videos supply the colour, so no token is an accent.
 *
 * The look is a quiet canvas, the frame, with rounded panels on it, and dark
 * chrome that floats over both. In the light theme the canvas is warm grey
 * and the panels nearly white. In the dark theme the canvas is near black and
 * the panels dark grey, so no large light surface remains at night. The
 * chrome, called ink, is dark in both, so the tab bar and a player look the
 * same over any content.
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
  /** Fills a quiet control on the frame, such as a pill or a round button. */
  frameControl: string;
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
  /** Fills a quiet control on a panel. */
  panelControl: string;
  /** Dark chrome in both themes: the tab bar, a player and what floats over content. */
  ink: string;
  /** Main text and icons on ink. */
  onInk: string;
  /** Secondary text on ink. */
  onInkMuted: string;
  /** Thin dividers and outlines on ink. */
  inkHairline: string;
  /** Laid over a control on ink while it is pressed. */
  inkPressed: string;
  /** Fills a quiet control on ink. */
  inkControl: string;
  /** What covers the app while it starts, and what a video plays on. Near black in both themes. */
  launch: string;
  /** The mark on `launch`. */
  onLaunch: string;
  /** A dark translucent layer for pills and controls over light photos. */
  scrimDark: string;
  /** Text and icons on `scrimDark`. */
  onScrimDark: string;
  /** A light translucent layer for pills and controls over dark photos. */
  scrimLight: string;
  /** Text and icons on `scrimLight`. */
  onScrimLight: string;
  /**
   * The tint of Liquid Glass on iOS, the ink made translucent. Glass
   * floats over photos of any colour, so the tint is strong enough that the
   * foreground of ink stays readable on it over a white or a black
   * photo. The contrast test checks both extremes.
   */
  glassTint: string;
  /**
   * The shadow under chrome that floats over content without Liquid Glass,
   * so a bar stays apart from dark content that scrolls under it.
   */
  floatShadow: string;
};

export type ColorName = keyof Colors;

/** A surface that content sits on. Each one has its own foreground colours. */
export type Surface = "frame" | "panel" | "ink";

/** The colour roles every surface has. */
export type SurfaceRoles = {
  background: ColorName;
  foreground: ColorName;
  muted: ColorName;
  hairline: ColorName;
  pressed: ColorName;
  control: ColorName;
};

/** Which token fills each role on each surface. */
export const SURFACES: Record<Surface, SurfaceRoles> = {
  frame: {
    background: "frame",
    foreground: "onFrame",
    muted: "onFrameMuted",
    hairline: "frameHairline",
    pressed: "framePressed",
    control: "frameControl",
  },
  panel: {
    background: "panel",
    foreground: "onPanel",
    muted: "onPanelMuted",
    hairline: "panelHairline",
    pressed: "panelPressed",
    control: "panelControl",
  },
  ink: {
    background: "ink",
    foreground: "onInk",
    muted: "onInkMuted",
    hairline: "inkHairline",
    pressed: "inkPressed",
    control: "inkControl",
  },
};

const onInk = {
  onInk: "#F7F5F0",
  onInkMuted: "#B3AEA6",
  inkHairline: "rgba(247, 245, 240, 0.16)",
  inkPressed: "rgba(247, 245, 240, 0.14)",
} as const;

// The launch screen is one picture for both themes, so its colours are shared.
const launch = { launch: "#0E0E0D", onLaunch: "#F4F1EB" } as const;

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
    frame: "#EBE8E2",
    onFrame: "#171614",
    onFrameMuted: "#5C5852",
    frameHairline: "rgba(23, 22, 20, 0.14)",
    framePressed: "rgba(23, 22, 20, 0.1)",
    frameControl: "#FBFAF7",
    panel: "#FBFAF7",
    onPanel: "#171614",
    onPanelMuted: "#5C5852",
    panelHairline: "rgba(23, 22, 20, 0.12)",
    panelPressed: "rgba(23, 22, 20, 0.12)",
    panelControl: "#EDEAE4",
    ink: "#171614",
    ...onInk,
    inkControl: "#32302D",
    ...launch,
    glassTint: "rgba(23, 22, 20, 0.72)",
    floatShadow: "rgba(14, 14, 13, 0.24)",
    ...scrims,
  },
  dark: {
    frame: "#0E0E0D",
    onFrame: "#F4F1EB",
    onFrameMuted: "#A6A199",
    frameHairline: "rgba(244, 241, 235, 0.14)",
    framePressed: "rgba(244, 241, 235, 0.14)",
    frameControl: "#242220",
    // A shade lighter than on the frame, so text keeps about the same contrast
    // on the lighter panel.
    panel: "#1C1B19",
    onPanel: "#F7F5F0",
    onPanelMuted: "#B0ABA3",
    panelHairline: "rgba(247, 245, 240, 0.14)",
    panelPressed: "rgba(247, 245, 240, 0.16)",
    panelControl: "#302E2B",
    // Lighter than a panel, so that chrome stands apart from what lies under it.
    ink: "#2B2927",
    ...onInk,
    inkControl: "#454240",
    ...launch,
    glassTint: "rgba(43, 41, 39, 0.72)",
    floatShadow: "rgba(0, 0, 0, 0.5)",
    ...scrims,
  },
};
