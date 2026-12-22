import { IconButton, type LinkTarget, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useMemo, useRef } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { CommentsLink } from "../comments/CommentsLink";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { LikeControl, useLatest, useShownPosts } from "../page/LikeControl";
import { listMore, listStatus, postItem } from "../page/lists";
import { Timeline, type TimelineByline } from "../page/Timeline";
import { pageHref } from "../people/routes";
import { ReportLink } from "../report/ReportLink";
import type { AccountApi, Outcome } from "../session/controller";
import {
  type Byline,
  bylinesOf,
  type FeedEntry,
  storesFor,
  useSnapshot,
} from "../state/accountStores";
import type { Page } from "../state/pagedList";
import { PagedList } from "../state/pagedList";

const EXPLORE_LABELS = {
  loading: "explore.loading" as const,
  loadingMore: "explore.loadingMore" as const,
  loadMore: "explore.loadMore" as const,
};

/**
 * The explore sample: a random selection of recent posts, the same for
 * everyone, verified on this device, in pages. The request is unsigned.
 */
export function ExploreSample({ api, header }: { api: AccountApi; header: React.ReactElement }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const focused = useIsFocused();
  const { images, likes } = storesFor(api);
  const start = useRef<FocusTarget>(null);

  const [list] = useMemo(
    () => [new PagedList<FeedEntry>((cursor) => readExplorePage(api, cursor))],
    [api],
  );
  const snapshot = useSnapshot(list);

  useEffect(() => {
    void list.load();
  }, [list]);

  const likeable = useMemo(
    () => snapshot.items.filter((entry) => entry.post.kind === "text").map((entry) => entry.id),
    [snapshot.items],
  );
  useShownPosts(likes, likeable);
  const inView = useLatest(focused);
  useEffect(
    () =>
      likes.onGone(() => {
        if (inView.current) focus(start.current);
      }),
    [likes, inView],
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
                {...(entry.post.kind !== "unverified" && {
                  author: entry.post.author,
                })}
              />
              {!own && <ReportLink postId={entry.id} author={byline.name} />}
            </>
          ),
        });
      }),
    [snapshot.items, intl, linkTo, likes, api],
  );

  const theme = useTheme();
  const sampleHeader = (
    <View style={{ gap: theme.space.md }}>
      {header}
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "explore.heading" })}
          </Text>
        </View>
        <IconButton
          icon="refresh"
          label={intl.formatMessage({ id: "explore.refresh" })}
          onPress={() => void list.refresh()}
        />
      </View>
    </View>
  );

  return (
    <Timeline
      testID="explore-sample"
      images={{ store: images, active: focused }}
      startRef={start}
      header={sampleHeader}
      items={items}
      rule={intl.formatMessage({ id: "explore.rule" })}
      label={intl.formatMessage({ id: "explore.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      empty={{
        title: intl.formatMessage({ id: "explore.empty" }),
        body: "",
      }}
      status={listStatus(snapshot, list, intl, EXPLORE_LABELS)}
      more={listMore(snapshot, list, intl, EXPLORE_LABELS)}
      refresh={{
        refreshing: snapshot.refreshing,
        onRefresh: () => void list.refresh(),
      }}
    />
  );
}

function bylineOf(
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

function nameOf(byline: Byline, intl: IntlShape): string {
  const name = byline.kind === "profile" ? byline.profile.display_name.trim() : "";
  return name || intl.formatMessage({ id: "feed.unnamed" });
}

async function readExplorePage(
  api: AccountApi,
  cursor: string | null,
): Promise<Outcome<Page<FeedEntry>>> {
  const answer = await api.readExplore(cursor);
  if (!answer.ok) return answer;
  const authors = answer.value.posts
    .map((post) => (post.kind === "unverified" ? null : post.author))
    .filter((author): author is string => author !== null);
  const bylines = await bylinesOf(api, authors);
  const items = answer.value.posts.map((post): FeedEntry => {
    const author = post.kind === "unverified" ? null : post.author;
    return {
      id: post.id,
      post,
      byline: author === null ? { kind: "unknown" } : (bylines.get(author) ?? { kind: "unknown" }),
    };
  });
  return { ok: true, value: { items, nextCursor: answer.value.nextCursor } };
}
