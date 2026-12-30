import { Icon, Panel, Screen, Text, useTheme } from "@whitespace/ui";
import { Link, Stack } from "expo-router";
import { useIntl } from "react-intl";
import { Pressable, View } from "react-native";

export default function NotFoundScreen() {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Screen>
      <Stack.Screen options={{ title: intl.formatMessage({ id: "notFound.title" }) }} />
      <Panel>
        <Text variant="headline" role="heading">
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
          {/* The label may shrink and wrap, so large text or a long
              translation leaves room for the arrow. */}
          <View style={{ flexShrink: 1, minWidth: 0 }}>
            <Text variant="label">{intl.formatMessage({ id: "notFound.home" })}</Text>
          </View>
          {/* The text says where the link goes, so the arrow is decoration. */}
          <Icon name="forward" decorative />
        </Pressable>
      </Link>
    </Screen>
  );
}
