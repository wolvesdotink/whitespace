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
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";
import { TOPIC_NAMES, type Topic } from "./topics";

/**
 * Everybody's posts with one topic, the newest first. As with found posts,
 * they stay out of signed requests, the views and the likes: these name the
 * posts, and would tell the hub which topic a person reads.
 */
export function TopicScreen({ api, topic }: { api: AccountApi; topic: Topic }) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const leave = useLeave("/explore");
  const { images, blockStore } = storesFor(api);
  const [list] = useState(() =>
    entryList(api, (cursor) => api.readTopic(topic, cursor), blockStore),
  );
  useLeaveOut(blockStore, list, entryAuthor);
  useEffect(() => {
    void list.load();
  }, [list]);
  const snapshot = useSnapshot(list);
  const items = useEntryItems(api, snapshot.items, undefined, undefined, true);
  const name = intl.formatMessage({ id: TOPIC_NAMES[topic] });
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="topic">
      <Timeline
        testID="topic-timeline"
        images={{ store: images, active: focused }}
        header={<PageHeader name={name} />}
        items={items}
        rule={intl.formatMessage({ id: "topic.rule" })}
        label={intl.formatMessage({ id: "topic.is" }, { topic: name })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: intl.formatMessage({ id: "topic.empty" }) }}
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
