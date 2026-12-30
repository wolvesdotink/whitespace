import { RowGroup, Text, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { View } from "react-native";

/** Ways that belong together, as rows on one panel under a heading, such as in the account's settings. */
export function RowSection({
  title,
  children,
  testID,
}: {
  title: string;
  children: ReactNode;
  testID?: string;
}) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.sm, paddingTop: theme.space.sm }} testID={testID}>
      {/* It lines up with the icons of the rows. */}
      <View style={{ paddingHorizontal: theme.space.lg }}>
        <Text variant="label" tone="muted" level={2}>
          {title}
        </Text>
      </View>
      <RowGroup>{children}</RowGroup>
    </View>
  );
}
