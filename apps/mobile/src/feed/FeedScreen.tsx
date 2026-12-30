import {
  IconButton,
  Panel,
  PillButton,
  StoryRow,
  type StoryRowItem,
  Text,
  useTheme,
} from "@whitespace/ui";
import { useFocusEffect, useIsFocused, useRouter } from "expo-router";
import { useCallback, useEffect, useMemo, useRef } from "react";
import { useIntl } from "react-intl";
import { AppState, View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { useLatest } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { usePictures } from "../page/PageAvatar";
import { RuleLine } from "../page/RuleLine";
import { Timeline } from "../page/Timeline";
import { personName, pictureOfPerson } from "../people/PeopleList";
import { projectStoriesHref, storiesHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { useShownStories } from "../stories/useStories";
import { OpenMainKeys } from "../voice/OpenMainKeys";
import { endOfNew, firstSeen, newestOf, unopenedFirst } from "./rules";
import { useEntryItems } from "./useEntryItems";
import { useRuns } from "./useRuns";

/**
 * The following feed: the posts of the accounts this account follows,
 * newest first, as the hub orders them. Nothing is inserted, nothing is
 * ranked. The list draws at once; its first page loads when the tab first
 * comes into view, and again only on refresh or after a follow on this tab.
 */
export function FeedScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const { feed, images, likes, seen, storyRow, ownStories, opened } = storesFor(api);
  const focused = useIsFocused();
  const snapshot = useSnapshot(feed);
  const row = useSnapshot(storyRow);
  const live = useShownStories(api, useSnapshot(ownStories)).length > 0;
  const openedIds = useSnapshot(opened);
  const start = useRef<FocusTarget>(null);
  // The store takes a post that is gone out of the feed. On the screen in
  // view, the focused control left with it.
  const inView = useLatest(focused);
  useEffect(
    () =>
      likes.onGone(() => {
        if (inView.current) focus(start.current);
      }),
    [likes, inView],
  );

  // The first page loads when the screen mounts. Coming back to the tab
  // or to the app reads again only when a follow made the list stale or the
  // last read failed: `load` reads nothing otherwise. The focus event alone
  // is not enough, because a tab that appears with the signed-in layout can
  // be focused before it mounts.
  useEffect(() => {
    void feed.load();
  }, [feed]);
  useFocusEffect(
    useCallback(() => {
      const back = () =>
        void (feed.getSnapshot().first.kind === "error" ? feed.refresh() : feed.load());
      back();
      const front = AppState.addEventListener("change", (state) => {
        if (state === "active") back();
      });
      return () => front.remove();
    }, [feed]),
  );

  const end = endOfNew(snapshot);
  const { shown, runs } = useRuns(snapshot.items, firstSeen(snapshot));
  const entryItems = useEntryItems(api, shown);
  const items = useMemo(
    () =>
      entryItems.map((item) => {
        const run = runs.get(item.id);
        if (run === undefined || (item.kind !== "text" && item.kind !== "post")) return item;
        const label = intl.formatMessage(
          { id: run.closed ? "feed.openRun" : "feed.closeRun" },
          { more: run.others, name: isolate(item.byline?.name ?? "") },
        );
        return {
          ...item,
          below: <PillButton label={label} expanded={!run.closed} onPress={run.toggle} />,
        };
      }),
    [entryItems, runs, intl],
  );
  const stories = useMemo(() => unopenedFirst(row), [row]);
  const pictureUri = usePictures(
    useMemo(
      () => stories.flatMap(({ person }) => pictureOfPerson(person).picture ?? []),
      [stories],
    ),
  );
  const newest = newestOf(snapshot.items);
  // The time never goes back, also when another tab has seen more.
  const onReached = useCallback(() => {
    const storage = api.feedSeenStorage();
    if (newest !== null && newest > (storage.read() ?? 0)) storage.write(newest);
  }, [api, newest]);

  const own: StoryRowItem = {
    key: api.account,
    name: intl.formatMessage({ id: "storyRow.own" }),
    avatarName: "",
    state: "none",
    label: intl.formatMessage({ id: "storyRow.openOwn" }),
  };
  return (
    <Timeline
      testID="home-feed"
      images={{ store: images, active: focused }}
      onSeen={(id) => seen.saw("posts", id)}
      startRef={start}
      header={
        <View style={{ gap: theme.space.md }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
            <View style={{ flex: 1, minWidth: 0 }}>
              <Text variant="headline" role="heading">
                {intl.formatMessage({ id: "feed.title" })}
              </Text>
            </View>
            <IconButton
              icon="refresh"
              variant="soft"
              label={intl.formatMessage({ id: "feed.refresh" })}
              onPress={() => void feed.refresh()}
            />
          </View>
          <StoryRow
            testID="story-row"
            label={intl.formatMessage({ id: "storyRow.label" })}
            items={[
              ...(live ? [own] : []),
              ...stories.map(({ account, newestStoryId, person }): StoryRowItem => {
                const name = personName(person, intl);
                // The ring shows a new story to the eye only, so the name says it too.
                const seen = openedIds.has(newestStoryId);
                const { picture } = pictureOfPerson(person);
                const uri = picture && pictureUri(picture);
                return {
                  key: account,
                  name,
                  ...(uri !== undefined && { uri }),
                  state: seen ? "none" : "unopened",
                  label: intl.formatMessage(
                    { id: seen ? "storyRow.open" : "storyRow.openNew" },
                    { name: isolate(name) },
                  ),
                };
              }),
            ]}
            onOpen={(id) => {
              const isProject = stories.some((entry) => entry.account === id && entry.isProject);
              router.push(isProject ? projectStoriesHref(id) : storiesHref(id));
            }}
            add={{
              name: intl.formatMessage({ id: "storyRow.add" }),
              label: intl.formatMessage({ id: "ownProfile.newStory" }),
              onPress: () => router.push("/new-story"),
            }}
            {...(row.rest.length > 0 && {
              more: {
                label: intl.formatMessage({ id: "storyRow.more" }),
                onPress: () => void storyRow.more(),
                disabled: row.loadingMore,
              },
            })}
          />
          <OpenMainKeys api={api} after={focused ? snapshot.items : null} />
          {/* The line has the height of a target around its small print. */}
          <View style={{ marginVertical: -theme.space.sm }}>
            <RuleLine label={intl.formatMessage({ id: "feed.ruleOpen" })}>
              <Panel gap="sm">
                <Text>{intl.formatMessage({ id: "feed.rule" })}</Text>
                {row.shown.length > 0 && <Text>{intl.formatMessage({ id: "storyRow.rule" })}</Text>}
              </Panel>
            </RuleLine>
          </View>
        </View>
      }
      items={items}
      // The header states it, a press away.
      rule=""
      label={intl.formatMessage({ id: "feed.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      empty={{
        icon: "users",
        title: intl.formatMessage({ id: "feed.emptyTitle" }),
        body: intl.formatMessage({ id: "feed.emptyBody" }),
        action: {
          label: intl.formatMessage({ id: "feed.emptyAction" }),
          onPress: () => router.navigate("/explore"),
        },
      }}
      status={listStatus(snapshot, feed, intl)}
      more={listMore(snapshot, feed, intl)}
      {...(end !== null && {
        mark: {
          text: intl.formatMessage({ id: end.before === null ? "feed.end" : "feed.endBefore" }),
          before: end.before,
          onReached,
        },
      })}
      refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void feed.refresh() }}
    />
  );
}
