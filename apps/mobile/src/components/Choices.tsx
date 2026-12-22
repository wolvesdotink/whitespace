import { Text, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { View } from "react-native";

/** A set of choices a screen reader announces as one group, with its question. */
export function Choices({
  question,
  description = [],
  children,
  testID,
}: {
  question: string;
  description?: readonly string[];
  children: ReactNode;
  testID: string;
}) {
  const theme = useTheme();
  return (
    <View role="group" aria-label={question} testID={testID} style={{ gap: theme.space.sm }}>
      <Text variant="label">{question}</Text>
      {description.map((sentence) => (
        <Text key={sentence} tone="muted">
          {sentence}
        </Text>
      ))}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {children}
      </View>
    </View>
  );
}
