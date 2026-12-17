import { View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type ListProps = {
  /** The items, already translated, one fact each. */
  items: readonly string[];
  testID?: string;
};

/**
 * A bulleted list of short texts. The web build renders `ul` and `li`, so a
 * screen reader says how many items there are; the bullets are hidden from
 * it. The text takes the colours of the surface it sits on.
 */
export function List({ items, testID }: ListProps) {
  const theme = useTheme();
  return (
    <View testID={testID} role="list" style={{ gap: theme.space.sm }}>
      {items.map((item) => (
        <View key={item} role="listitem" style={{ flexDirection: "row", gap: theme.space.sm }}>
          <Text aria-hidden importantForAccessibility="no-hide-descendants">
            •
          </Text>
          <View style={{ flexShrink: 1 }}>
            <Text>{item}</Text>
          </View>
        </View>
      ))}
    </View>
  );
}
