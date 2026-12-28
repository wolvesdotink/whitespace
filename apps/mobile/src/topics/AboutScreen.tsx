import { IconButton, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { useEntryItems } from "../feed/useEntryItems";
import { listMore, listStatus } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline } from "../page/Timeline";
import type { AccountApi, Outcome, PostsPage } from "../session/controller";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";

/**
 * Everybody's posts about one thing, a topic or a place, the newest first. As
 * with found posts, they stay out of signed requests, the views and the likes:
 * these name the posts, and would tell the hub what a person reads about.
 */
export function AboutScreen({
  api,
  testID,
  name,
  label,
  rule,
  empty,
  read,
  leave,
}: {
  api: AccountApi;
  testID: string;
  name: string;
  /** What a screen reader says the list is. */
  label: string;
  /** How it is sorted. */
  rule: string;
  empty: string;
  /** One page of the posts. The first one given stays. */
  read: (cursor: string | null) => Promise<Outcome<PostsPage>>;
  leave: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { images, blockStore } = storesFor(api);
  const [list] = useState(() => entryList(api, read, blockStore));
  useLeaveOut(blockStore, list, entryAuthor);
  useEffect(() => {
    void list.load();
  }, [list]);
  const snapshot = useSnapshot(list);
  const items = useEntryItems(api, snapshot.items, undefined, undefined, true);
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID={testID}>
      <Timeline
        testID={`${testID}-timeline`}
        images={{ store: images, active: focused }}
        header={<PageHeader name={name} />}
        items={items}
        rule={rule}
        label={label}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: empty }}
        status={listStatus(snapshot, list, intl)}
        more={listMore(snapshot, list, intl)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar>
        <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}
