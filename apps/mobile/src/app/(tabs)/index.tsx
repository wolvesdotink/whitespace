import {
  EmptyState,
  Logo,
  logoSize,
  Panel,
  StoryRow,
  type StoryRowItem,
  Text,
  useTheme,
} from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Feed } from "../../feed/Feed";
import type { FeedItem, StoryPreview } from "../../feed/types";

// There is no API client yet, so nobody has posted anything. These stay
// empty until the app fetches real content. They are not sample data.
const NO_ITEMS: readonly FeedItem[] = [];
const NO_STORIES: readonly StoryPreview[] = [];

export default function HomeScreen() {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const stories: StoryRowItem[] = NO_STORIES.map(({ author, opened }) => {
    const name = author.displayName.trim() || intl.formatMessage({ id: "feed.unnamed" });
    return {
      key: author.id,
      name,
      ...(author.avatarUrl !== undefined && { uri: author.avatarUrl }),
      opened,
      label: intl.formatMessage({ id: opened ? "stories.opened" : "stories.unopened" }, { name }),
    };
  });

  return (
    <Feed
      testID="home-feed"
      label={intl.formatMessage({ id: "feed.label" })}
      items={NO_ITEMS}
      header={
        <View style={{ gap: theme.space.lg }}>
          <View
            style={{
              paddingHorizontal: theme.space.xl,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: theme.space.lg,
            }}
          >
            <Logo width={logoSize.header} label={intl.formatMessage({ id: "app.name" })} />
            <View style={{ flexShrink: 1 }}>
              <Text variant="eyebrow" tone="muted">
                {intl.formatMessage({ id: "tabs.home" })}
              </Text>
            </View>
          </View>
          <StoryRow
            label={intl.formatMessage({ id: "stories.label" })}
            items={stories}
            // Story playback is not built yet.
            onOpen={() => {}}
            own={{
              name: intl.formatMessage({ id: "stories.yours" }),
              state: "none",
              label: intl.formatMessage({ id: "stories.add" }),
              onPress: () => router.navigate("/create"),
            }}
          />
        </View>
      }
      empty={
        <Panel padding="sm">
          <EmptyState
            icon="users"
            title={intl.formatMessage({ id: "feed.emptyTitle" })}
            body={intl.formatMessage({ id: "feed.emptyBody" })}
            action={{
              label: intl.formatMessage({ id: "feed.emptyAction" }),
              onPress: () => router.navigate("/explore"),
            }}
          />
        </Panel>
      }
    />
  );
}
