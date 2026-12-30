import { IconButton, Pill, RowGroup, Text, useSurface, useTheme } from "@whitespace/ui";
import { Fragment, useEffect, useMemo, useRef } from "react";
import { useIntl } from "react-intl";
import { Pressable, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { whenOf } from "../i18n/when";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { bylineOf, nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { type Byline, storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { BackupAsk } from "./BackupScreen";
import { groupTitle, namesIn } from "./group";
import { NoMessages } from "./NoMessages";
import { RestoreState } from "./RestoreState";
import { conversationHref, groupHref, NEW_GROUP_PATH } from "./routes";
import { type Chat, chatsOf } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/** With less room than this for a name, in points, the time goes under it. */
const LEAST_NAME = 160;

/**
 * The people and the groups the account has messages with, the newest message
 * first. It says that something is new and not how much (docs/PLAN.md,
 * "Counts").
 */
export function ConversationsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave("/profile");
  const { store, front, phase, conversations, people, problem } = useConversations(
    api,
    api.account,
  );
  const { restore } = useSnapshot(store.backup);
  const chats = useMemo(
    () => chatsOf(conversations, store.placeOf, store.asksAbout),
    [conversations, store],
  );
  // A group stands here before its first message.
  const isEmpty = chats.every(({ at }) => at === null);
  const { announcer } = storesFor(api);
  const linkTo = useLinkTo();
  const titleOf = (id: string, group: NonNullable<Chat["group"]>) => {
    const members = store.members(id);
    return groupTitle(group, members, namesIn(people, intl, [api.account, ...members]), intl);
  };
  const newest = chats.find((chat) => chat.unread);
  const at = newest?.at ?? 0;
  const inGroup = newest?.group ? isolate(titleOf(newest.place, newest.group)) : null;
  const byline = newest && people.get(newest.place);
  const from = byline === undefined ? null : isolate(nameOf(byline, intl));
  // When the newest message came that the page has shown or said.
  const said = useRef<number | null>(null);
  useEffect(() => {
    if (!front || phase !== "ready") return;
    // The name follows.
    if (at > 0 && inGroup === null && from === null) return;
    if (said.current !== null && at > said.current) {
      if (inGroup !== null) announcer.say("messages.group.heardIn", { group: inGroup });
      else if (from !== null) announcer.say("messages.heardFrom", { name: from });
    }
    said.current = Math.max(at, said.current ?? 0);
  }, [front, phase, at, inGroup, from, announcer]);
  const rows = chats.map((chat) => {
    const { place, group } = chat;
    if (group !== null) {
      const name = titleOf(place, group);
      const link = linkTo(groupHref(place));
      const label = intl.formatMessage({ id: "messages.group.open" }, { group: isolate(name) });
      return <ChatRow key={place} chat={chat} byline={{ name, open: { label, ...link } }} />;
    }
    const byline = people.get(place);
    return byline && <PersonRow key={place} chat={chat} byline={byline} />;
  });
  const list = chats.length > 0 && (
    <Fragment key="chats">
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "messages.rule" })}
      </Text>
      <RowGroup>{rows}</RowGroup>
    </Fragment>
  );
  const ask = chats.length > 0 && <BackupAsk key="ask" api={api} store={store.backup} />;
  return (
    <ActionScreen testID="conversations" back={leave}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <Text variant="headline" level={1}>
            {intl.formatMessage({ id: "messages.title" })}
          </Text>
        </View>
        {phase === "ready" && (
          <IconButton
            icon="add"
            variant="soft"
            label={intl.formatMessage({ id: "messages.group.new" })}
            {...linkTo(NEW_GROUP_PATH)}
          />
        )}
      </View>
      <OpeningState store={store} phase={phase} problem={problem} />
      <RestoreState api={api} store={store.backup} />
      {/* The notice of a restore says itself what came and what did not. */}
      {phase === "ready" && problem === null && restore === null && isEmpty && (
        <NoMessages api={api} store={store.backup} front={front} hasChats={chats.length > 0} />
      )}
      {/* What came back shows first. In one list the question keeps its text when it moves. */}
      {restore === null ? [ask, list] : [list, ask]}
    </ActionScreen>
  );
}

function PersonRow({ chat, byline }: { chat: Chat; byline: Byline }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const link = linkTo(conversationHref(chat.place));
  const line = bylineOf(byline, intl, () => link);
  // The name of the link holds all that it shows.
  const who = [isolate(line.name), ...(line.handle === undefined ? [] : [line.handle])].join(", ");
  const label = intl.formatMessage({ id: "messages.open" }, { who });
  return <ChatRow chat={chat} byline={{ ...line, open: { label, ...link } }} />;
}

/**
 * One chat, a row on the panel of all of them. All of it opens the chat, and
 * its name is the one link that a keyboard and a screen reader find.
 */
function ChatRow({ chat, byline }: { chat: Chat; byline: TimelineByline }) {
  const intl = useIntl();
  const theme = useTheme();
  const surface = useSurface();
  const last = chat.at === null ? null : whenOf(chat.at, intl);
  return (
    <Pressable
      onPress={byline.open?.onPress}
      accessible={false}
      focusable={false}
      tabIndex={-1}
      testID="chat"
      style={({ pressed }) => ({
        padding: theme.space.sm,
        borderRadius: theme.radius.card,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          justifyContent: "space-between",
          columnGap: theme.space.sm,
        }}
      >
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_NAME, minWidth: 0 }}>
          <BylineView byline={byline} size="row" whole={false} />
        </View>
        <View style={{ alignItems: "flex-end", gap: theme.space.xs }}>
          {last !== null && chat.at !== null && (
            <Text
              variant="caption"
              tone="muted"
              spoken={intl.formatMessage({ id: "messages.last" }, { date: dateOf(chat.at) })}
            >
              {last.text}
            </Text>
          )}
          {chat.unread && <Pill scrim="ink">{intl.formatMessage({ id: "messages.new" })}</Pill>}
        </View>
      </View>
      {chat.at === null && chat.live && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "messages.group.empty" })}
        </Text>
      )}
      {chat.asks && (
        <Text variant="label">{intl.formatMessage({ id: "messages.asking.waits" })}</Text>
      )}
      {chat.asksWho && (
        <Text variant="label">{intl.formatMessage({ id: "messages.cameBack.waits" })}</Text>
      )}
    </Pressable>
  );
}
