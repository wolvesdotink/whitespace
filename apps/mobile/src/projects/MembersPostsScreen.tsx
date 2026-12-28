import { IconButton, useTheme } from "@whitespace/ui";
import { Redirect, useIsFocused } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import type { FocusTarget } from "../components/focus";
import { useEntryItems } from "../feed/useEntryItems";
import { isolate } from "../i18n/isolate";
import { useDropGone } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline } from "../page/Timeline";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi } from "../session/controller";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";
import { PROJECTS_PATH, projectPageHref } from "./routes";

/**
 * What stands in a project that only its members read, newest first. The
 * posts of a public one are on its page. While that page is down, a post here can still be public elsewhere, and the hub does not say which
 * is. The timeline reports no view: the hub counts none of a post that not
 * everybody reads.
 */
export function MembersPostsScreen({
  api,
  id,
  organisation = null,
}: {
  api: AccountApi;
  id: string;
  /** For which organisation the account reads them, if it is no member itself. */
  organisation?: string | null;
}) {
  const leave = useLeave(PROJECTS_PATH);
  const read = useCallback(
    () => (organisation === null ? api.projects : api.projectsOf(organisation)).read(id),
    [api, id, organisation],
  );
  return (
    <Opening testID="members-posts" back={leave} read={read}>
      {({ name, isPrivate, pageRemoved, pageDown }) =>
        isPrivate ? (
          <Posts
            api={api}
            id={id}
            name={name}
            means={
              pageRemoved
                ? "membersPosts.removed"
                : pageDown
                  ? "membersPosts.down"
                  : "membersPosts.means"
            }
            leave={leave}
          />
        ) : (
          <Redirect href={projectPageHref(id)} />
        )
      }
    </Opening>
  );
}

function Posts({
  api,
  id,
  name,
  means,
  leave,
}: {
  api: AccountApi;
  id: string;
  name: string;
  /** Who sees the posts. */
  means: "membersPosts.means" | "membersPosts.removed" | "membersPosts.down";
  leave: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { images, likes, blockStore } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  // The posts live as long as the screen: nothing keeps them after it closes.
  const [list] = useState(() =>
    entryList(
      api,
      (cursor) => api.readProjectPosts(id, cursor, means === "membersPosts.means"),
      blockStore,
    ),
  );
  useLeaveOut(blockStore, list, entryAuthor);
  useDropGone(likes, list, focused, start);
  useEffect(() => void list.load(), [list]);
  const snapshot = useSnapshot(list);
  const items = useEntryItems(api, snapshot.items);
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="members-posts">
      <Timeline
        testID="members-posts-timeline"
        images={{ store: images, active: focused }}
        startRef={start}
        header={
          <PageHeader
            name={intl.formatMessage({ id: "membersPosts.title" })}
            description={intl.formatMessage({ id: means }, { name: isolate(name) })}
          />
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: "membersPosts.title" })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: intl.formatMessage({ id: "membersPosts.none" }) }}
        status={listStatus(snapshot, list, intl)}
        more={listMore(snapshot, list, intl)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar testID="members-posts-actions">
        <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}
