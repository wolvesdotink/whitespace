import { Text, useTheme } from "@whitespace/ui";
import type { ReactNode, Ref } from "react";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";

/** A part of a screen under a heading, which takes focus when the focused row below it leaves. */
export function Section({
  title,
  start,
  children,
}: {
  title: string;
  start?: Ref<FocusTarget>;
  children: ReactNode;
}) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.sm }}>
      <View ref={start} tabIndex={-1}>
        <Text variant="title" level={2}>
          {title}
        </Text>
      </View>
      {children}
    </View>
  );
}
