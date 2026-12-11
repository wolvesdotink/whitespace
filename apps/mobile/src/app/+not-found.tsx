import { Icon, Panel, Screen, Text, useTheme } from "@whitespace/ui";
import { Link, Stack } from "expo-router";
import { useIntl } from "react-intl";
import { Pressable } from "react-native";

// The navigation header covers the top edge.
const EDGES = ["right", "bottom", "left"] as const;

export default function NotFoundScreen() {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Screen edges={EDGES}>
      <Stack.Screen options={{ title: intl.formatMessage({ id: "notFound.title" }) }} />
      <Panel>
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "notFound.body" })}
        </Text>
      </Panel>
      {/* The link sits on the frame below the panel, in line with its text.
          Link merges its own style into the child and drops a style
          function, so the style below is a plain object. */}
      <Link href="/" asChild>
        <Pressable
          style={{
            flexDirection: "row",
            alignItems: "center",
            alignSelf: "flex-start",
            gap: theme.space.xs,
            minHeight: theme.touch.min,
            paddingHorizontal: theme.space.xl,
          }}
        >
          <Text variant="label">{intl.formatMessage({ id: "notFound.home" })}</Text>
          {/* The text says where the link goes, so the arrow is decoration. */}
          <Icon name="forward" decorative />
        </Pressable>
      </Link>
    </Screen>
  );
}
