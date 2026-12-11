import type { Colors } from "@whitespace/ui";
import { DarkTheme } from "expo-router";

/**
 * The screen backgrounds sit on the frame, which is near black in both colour
 * schemes. So the navigation theme is always the dark one, coloured from the
 * frame tokens. The native header is off, see the root layout. Its colours
 * are set all the same, so a screen that turns it on still fits the frame.
 */
export function navigationTheme(colors: Colors) {
  return {
    ...DarkTheme,
    colors: {
      ...DarkTheme.colors,
      primary: colors.onFrame,
      background: colors.frame,
      card: colors.frame,
      text: colors.onFrame,
      border: colors.frameHairline,
      notification: colors.onFrame,
    },
  };
}

/** Light status bar content, for the near-black frame in both schemes. */
export const STATUS_BAR_STYLE = "light";
