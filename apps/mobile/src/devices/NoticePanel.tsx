import { Panel, Text, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { View } from "react-native";

/** A sentence, and the buttons that answer it. */
export function NoticePanel({
  sentence,
  help,
  children,
}: {
  sentence: string;
  help?: string;
  children: ReactNode;
}) {
  const theme = useTheme();
  return (
    <Panel testID="account-notice" padding="lg">
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          gap: theme.space.sm,
        }}
      >
        <View
          // The buttons stand beside the sentence where it keeps a readable width.
          style={{
            flexGrow: 1,
            flexShrink: 1,
            flexBasis: help === undefined ? 200 : 320,
            gap: theme.space.sm,
          }}
        >
          <Text role="alert">{sentence}</Text>
          {help !== undefined && <Text>{help}</Text>}
        </View>
        <View
          style={{ flexDirection: "row", flexShrink: 1, flexWrap: "wrap", gap: theme.space.sm }}
        >
          {children}
        </View>
      </View>
    </Panel>
  );
}
