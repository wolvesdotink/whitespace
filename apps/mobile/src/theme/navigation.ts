import type { Theme } from "@whitespace/ui";
import { DarkTheme, DefaultTheme } from "expo-router";
import { useEffect, useSyncExternalStore } from "react";
import { Platform } from "react-native";

/**
 * The screen backgrounds sit on the frame, so the navigation theme takes its
 * colours. The native header is off, see the root layout. Its colours are set
 * all the same, so a screen that turns it on still fits the frame.
 */
export function navigationTheme({ scheme, colors }: Pick<Theme, "scheme" | "colors">) {
  const base = scheme === "dark" ? DarkTheme : DefaultTheme;
  return {
    ...base,
    colors: {
      ...base.colors,
      primary: colors.onFrame,
      background: colors.frame,
      card: colors.frame,
      text: colors.onFrame,
      border: colors.frameHairline,
      notification: colors.onFrame,
    },
  };
}

let stages = 0;
const listeners = new Set<() => void>();
const change = (by: 1 | -1) => {
  stages += by;
  for (const listener of listeners) listener();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

/** Keeps the top edge of the screen dark while `on`, for a screen that is a `Stage`. */
export function useStageEdge(on: boolean): void {
  useEffect(() => {
    if (!on) return;
    change(1);
    return () => change(-1);
  }, [on]);
}

/** Whether a `Stage` fills the screen, so that what lies over its top edge is dark too. */
export function useOnStage(): boolean {
  const get = () => stages > 0;
  return useSyncExternalStore(subscribe, get, get);
}

/** Gives the bar of a phone's browser `color`, which the page sets to the launch screen's at first. */
export function useBrowserBar(color: string): void {
  useEffect(() => {
    if (Platform.OS !== "web") return;
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", color);
  }, [color]);
}
