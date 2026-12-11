import { Logo, Panel, Pill, Screen, Text, useTheme } from "@whitespace/ui";
import { Stack } from "expo-router";
import { useIntl } from "react-intl";

// The navigation header covers the top edge.
const EDGES = ["right", "bottom", "left"] as const;

export default function HomeScreen() {
  const intl = useIntl();
  const { scheme } = useTheme();
  return (
    <Screen edges={EDGES}>
      <Stack.Screen options={{ title: intl.formatMessage({ id: "app.name" }) }} />
      <Logo size={56} />
      <Panel gap="lg">
        <Text variant="display" role="heading">
          {intl.formatMessage({ id: "home.title" })}
        </Text>
        <Text tone="muted">{intl.formatMessage({ id: "home.body" })}</Text>
        {/* A dark pill on a light panel and a light one on a dark panel. */}
        <Pill scrim={scheme === "dark" ? "light" : "dark"}>
          {intl.formatMessage({ id: "home.postCount" }, { count: 0 })}
        </Pill>
      </Panel>
      <Text variant="caption" tone="muted" align="center">
        {intl.formatMessage({ id: "home.today" }, { today: new Date() })}
      </Text>
    </Screen>
  );
}
