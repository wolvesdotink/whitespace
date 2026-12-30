import { createContext, type ReactNode, useContext } from "react";
import { type Colors, SURFACES, type Surface, type SurfaceRoles } from "../tokens/colors";
import { useTheme } from "./ThemeProvider";

// Content outside any Screen or Panel, such as a navigation header, sits on
// the frame, so that is the default.
const SurfaceContext = createContext<Surface>("frame");

export type SurfaceProviderProps = {
  surface: Surface;
  children: ReactNode;
};

/**
 * Tells everything below it which surface it sits on. `Screen` and `Panel`
 * set it, so callers rarely need it. The nearest provider wins, so a panel in
 * a panel is a panel, and a screen in a panel is the frame again.
 */
export function SurfaceProvider({ surface, children }: SurfaceProviderProps) {
  return <SurfaceContext.Provider value={surface}>{children}</SurfaceContext.Provider>;
}

/** The colours of a surface, by role. */
export type SurfaceColors = Record<keyof SurfaceRoles, string> & { surface: Surface };

/** Returns the surface the caller sits on and its colours in the current theme. */
export function useSurface(): SurfaceColors {
  const surface = useContext(SurfaceContext);
  const { colors } = useTheme();
  return resolveSurface(surface, colors);
}

function resolveSurface(surface: Surface, colors: Colors): SurfaceColors {
  const roles = SURFACES[surface];
  return {
    surface,
    background: colors[roles.background],
    foreground: colors[roles.foreground],
    muted: colors[roles.muted],
    hairline: colors[roles.hairline],
    pressed: colors[roles.pressed],
    control: colors[roles.control],
  };
}
