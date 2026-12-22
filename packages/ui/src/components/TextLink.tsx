import { Text as NativeText } from "react-native";
import { type LinkTarget, linkPressable } from "./link";

/** A link inside a `Text`, in that text's style, underlined. */
export function TextLink({ children, ...target }: LinkTarget & { children: string }) {
  return (
    <NativeText {...linkPressable(target)} style={{ textDecorationLine: "underline" }}>
      {children}
    </NativeText>
  );
}
