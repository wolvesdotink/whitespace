import { IconButton, type LinkTarget, StoryRow, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useIsFocused, useRouter } from "expo-router";
import { useCallback, useEffect, useMemo, useRef } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { CommentsLink } from "../comments/CommentsLink";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { LikeControl, useLatest, useShownPosts } from "../page/LikeControl";
import { listMore, listStatus, postItem } from "../page/lists";
import { Timeline, type TimelineByline } from "../page/Timeline";
import { pageHref, storiesHref } from "../people/routes";
import { ReportLink } from "../report/ReportLink";
import type { AccountApi } from "../session/controller";
import { type Byline, storesFor, useSnapshot } from "../state/accountStores";

/**
 * The following feed: the posts of the accounts this account follows,
 * newest first, as the hub orders them. Nothing is inserted, nothing is
 * ranked. The list draws at once; its first page loads when the tab first
 * comes into view, and again only on refresh or after a follow on this tab.
 */
export function FeedScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const theme = useTheme();
  const { feed, images, likes, storyRow, opened } = storesFor(api);
  const focused = useIsFocused();
  const snapshot = useSnapshot(feed);
  const row = useSnapshot(storyRow);
  const openedIds = useSnapshot(opened);
  const start = useRef<FocusTarget>(null);
  // Only a verified post can be liked: its id is the post the person reads.
  const likeable = useMemo(
    () => snapshot.items.filter((entry) => entry.post.kind === "text").map((entry) => entry.id),
    [snapshot.items],
  );
  useShownPosts(likes, likeable);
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
  // reads again only when a follow made the list stale: `load` reads
  // nothing otherwise. The focus event alone is not enough, because a tab
  // that appears with the signed-in layout can be focused before it mounts.
  useEffect(() => {
    void feed.load();
  }, [feed]);
  useFocusEffect(
    useCallback(() => {
      void feed.load();
    }, [feed]),
  );

  const items = useMemo(
    () =>
      snapshot.items.map((entry) => {
        const byline = bylineOf(entry.byline, intl, (handle, account) =>
          linkTo(pageHref(handle, account)),
        );
        const own = entry.post.kind !== "unverified" && entry.post.author === api.account;
        return postItem(entry.post, intl, {
          byline,
          menu: (
            <>
              <LikeControl store={likes} postId={entry.id} />
              <CommentsLink
                postId={entry.id}
                {...(entry.post.kind !== "unverified" && { author: entry.post.author })}
              />
              {!own && <ReportLink postId={entry.id} author={byline.name} />}
            </>
          ),
        });
      }),
    [snapshot.items, intl, linkTo, likes, api],
  );

  return (
    <Timeline
      testID="home-feed"
      images={{ store: images, active: focused }}
      startRef={start}
      header={
        <View style={{ gap: theme.space.md }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
            <View style={{ flex: 1, minWidth: 0 }}>
              <Text variant="title" role="heading">
                {intl.formatMessage({ id: "feed.title" })}
              </Text>
            </View>
            <IconButton
              icon="refresh"
              label={intl.formatMessage({ id: "feed.refresh" })}
              onPress={() => void feed.refresh()}
            />
          </View>
          <StoryRow
            testID="story-row"
            label={intl.formatMessage({ id: "storyRow.label" })}
            items={row.shown.map(({ account, newestStoryId, byline }) => {
              const name = nameOf(byline, intl);
              // The ring shows a new story to the eye only, so the name says it too.
              const seen = openedIds.has(newestStoryId);
              return {
                key: account,
                name,
                state: seen ? "opened" : "unopened",
                label: intl.formatMessage(
                  { id: seen ? "storyRow.open" : "storyRow.openNew" },
                  { name: isolate(name) },
                ),
              };
            })}
            onOpen={(account) => router.push(storiesHref(account))}
            {...(row.rest.length > 0 && {
              more: {
                label: intl.formatMessage({ id: "storyRow.more" }),
                onPress: () => void storyRow.more(),
                disabled: row.loadingMore,
              },
            })}
          />
        </View>
      }
      items={items}
      rule={intl.formatMessage({ id: "feed.rule" })}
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
      refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void feed.refresh() }}
    />
  );
}

/** The author line of a feed post, which leads to the author's page when it has a handle. */
export function bylineOf(
  byline: Byline,
  intl: IntlShape,
  open: (handle: string, account: string) => LinkTarget,
): TimelineByline {
  switch (byline.kind) {
    case "profile": {
      const { profile } = byline;
      const name = nameOf(byline, intl);
      return {
        name,
        handle: intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle }),
        open: {
          label: intl.formatMessage(
            { id: "feed.openAuthor" },
            { name: isolate(name), handle: isolate(profile.handle) },
          ),
          ...open(profile.handle, profile.account),
        },
      };
    }
    case "none":
    case "unknown":
      return { name: nameOf(byline, intl) };
  }
}

/** The name an account shows under: its display name, or a stand-in when it has none. */
export function nameOf(byline: Byline, intl: IntlShape): string {
  const name = byline.kind === "profile" ? byline.profile.display_name.trim() : "";
  return name || intl.formatMessage({ id: "feed.unnamed" });
}
