import { EmptyState, Panel, Text } from "@whitespace/ui";
import { useEffect, useMemo, useRef } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf, nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { type Byline, storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { conversationHref } from "./routes";
import { type Chat, chatsOf } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/**
 * The people the account has messages with, the newest message first. It says
 * that something is new and not how much (docs/PLAN.md, "Counts").
 */
export function ConversationsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/profile");
  const { store, front, phase, conversations, people, problem } = useConversations(api, null);
  const chats = useMemo(() => chatsOf(conversations), [conversations]);
  const { announcer } = storesFor(api);
  // When the newest message came that the page has shown or said.
  const said = useRef<number | null>(null);
  useEffect(() => {
    if (!front || phase !== "ready") return;
    const newest = chats.find((chat) => chat.unread);
    const byline = newest && people.get(newest.account);
    if (newest !== undefined && byline === undefined) return;
    const at = newest?.at ?? 0;
    if (byline !== undefined && said.current !== null && at > said.current) {
      announcer.say("messages.heardFrom", { name: isolate(nameOf(byline, intl)) });
    }
    said.current = Math.max(at, said.current ?? 0);
  }, [front, phase, chats, people, announcer, intl]);
  return (
    <ActionScreen testID="conversations" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "messages.title" })}
      </Text>
      <OpeningState store={store} phase={phase} problem={problem} />
      {phase === "ready" && problem === null && chats.length === 0 && (
        <EmptyState
          icon="message"
          title={intl.formatMessage({ id: "messages.emptyTitle" })}
          body={intl.formatMessage({ id: "messages.emptyBody" })}
        />
      )}
      {chats.length > 0 && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "messages.rule" })}
        </Text>
      )}
      {chats.map((chat) => {
        const byline = people.get(chat.account);
        return byline && <ChatPanel key={chat.account} chat={chat} byline={byline} />;
      })}
    </ActionScreen>
  );
}

function ChatPanel({ chat, byline }: { chat: Chat; byline: Byline }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const link = linkTo(conversationHref(chat.account));
  const line = bylineOf(byline, intl, () => link);
  // The name of the link holds all that it shows.
  const who = [isolate(line.name), ...(line.handle === undefined ? [] : [line.handle])].join(", ");
  const label = intl.formatMessage({ id: "messages.open" }, { who });
  return (
    <Panel gap="xs" testID="chat">
      <BylineView byline={{ ...line, open: { label, ...link } }} />
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "messages.last" }, { date: dateOf(chat.at) })}
      </Text>
      {chat.unread && <Text variant="label">{intl.formatMessage({ id: "messages.new" })}</Text>}
    </Panel>
  );
}
