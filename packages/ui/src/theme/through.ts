import { StyleSheet } from "react-native";

/**
 * Lets a finger through a box to what lies under it, while what stands in the
 * box takes it. As a style of its own: react-native-web makes this value from
 * style sheets alone, and a browser drops it from an inline style without a
 * word, so that the empty box takes every press.
 */
export const { through } = StyleSheet.create({ through: { pointerEvents: "box-none" } });
