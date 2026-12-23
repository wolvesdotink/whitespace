import { Text, useTheme } from "@whitespace/ui";
import { View } from "react-native";

/** The neutral card in the place of a block this app cannot show (posts protocol section 8.2). */
export function UnsupportedCard({ text }: { text: string }) {
  const theme = useTheme();
  return (
    <View
      style={{
        paddingHorizontal: theme.space.xl - theme.space.sm,
        paddingVertical: theme.space.lg,
        borderRadius: theme.radius.card,
        borderWidth: theme.borderWidth.thin,
        borderColor: theme.colors.panelHairline,
      }}
    >
      <Text tone="muted">{text}</Text>
    </View>
  );
}
