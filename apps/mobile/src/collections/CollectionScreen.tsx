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
import type { AccountApi, Collection } from "../session/controller";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";
import { inWords } from "./words";

/**
 * The posts of one collection in the order the Whitespace team gave them, all
 * in one answer. As with a topic, they stay out of signed requests, the views
 * and the likes, which would tell the hub which collection a person reads.
 */
export function CollectionScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const leave = useLeave("/explore");
  const { images, blockStore } = storesFor(api);
  const [list] = useState(() =>
    entryList<Collection>(api, () => api.readCollection(id), blockStore),
  );
  useLeaveOut(blockStore, list, entryAuthor);
  useEffect(() => {
    void list.load();
  }, [list]);
  const snapshot = useSnapshot(list);
  const items = useEntryItems(api, snapshot.items, undefined, undefined, true);
  const { meta } = snapshot;
  const label = intl.formatMessage({ id: "collections.one" });
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="collection">
      <Timeline
        testID="collection-timeline"
        images={{ store: images, active: focused }}
        header={
          <PageHeader
            name={meta === undefined ? label : inWords(meta.title, intl.locale)}
            {...(meta !== undefined && {
              identifier: intl.formatMessage(
                { id: "collections.until" },
                { date: new Date(meta.ends_at * 1000) },
              ),
              description: inWords(meta.sentence, intl.locale),
            })}
          />
        }
        items={items}
        rule={intl.formatMessage({ id: "collections.rule" })}
        label={label}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: intl.formatMessage({ id: "collections.empty" }) }}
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
