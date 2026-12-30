import { Platform, Text } from "react-native";

/** Takes text off the screen, and keeps it for a screen reader. */
const UNSEEN: Record<string, unknown> = {
  position: "absolute",
  width: 1,
  height: 1,
  overflow: "hidden",
  clipPath: "inset(50%)",
  whiteSpace: "nowrap",
};

/**
 * Text that a browser's screen reader alone finds. A phone's finds nothing
 * that has no size, so there the text goes to the label of what it is about.
 */
export function Unseen({ children }: { children: string }) {
  if (Platform.OS !== "web") return null;
  return <Text style={UNSEEN}>{children}</Text>;
}
