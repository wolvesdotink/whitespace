import { type LinkTarget, linkPressable, Text, useSurface, useTheme } from "@whitespace/ui";
import { Pressable, View } from "react-native";

/**
 * A line above something published that its reader has to know: that it is
 * advertising, or that its author got a new key by email. All of it is one link
 * to `page`, if there is one.
 */
export function MarkLine({
  text,
  page,
  testID,
}: {
  text: string;
  page: LinkTarget | undefined;
  testID: string;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const line = (
    <Text variant="label" testID={testID}>
      {text}
    </Text>
  );
  return page === undefined ? (
    line
  ) : (
    <View style={{ flexDirection: "row" }}>
      <Pressable
        {...linkPressable(page)}
        style={({ pressed }) => ({
          flexShrink: 1,
          minWidth: 0,
          minHeight: theme.touch.min,
          justifyContent: "center",
          borderRadius: theme.radius.pill,
          backgroundColor: pressed ? surface.pressed : undefined,
        })}
      >
        {line}
      </Pressable>
    </View>
  );
}
