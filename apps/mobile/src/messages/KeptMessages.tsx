import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { useSystemBack } from "../components/systemBack";
import { isolate } from "../i18n/isolate";
import { PicturesContext } from "../page/PageAvatar";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import type { AccountApi } from "../session/controller";
import { bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { Lines, useLines } from "./ConversationScreen";
import { groupTitle, namesIn } from "./group";
import { type Chat, type ConversationStore, chatsOf, type MessagesSnapshot } from "./store";
import { OpeningState } from "./useConversations";

type Held = MessagesSnapshot & { readonly store: ConversationStore };

/**
 * The messages that this device holds, to read and for nothing else, after a
 * way back by mail signed it out. The hub takes nothing from it any more, so
 * nothing is sent and nothing new comes. It stands over the app, whose pages
 * this device cannot use, so it has no page of its own to link to.
 */
export function KeptMessages({ api, leave }: { api: AccountApi; leave: () => void }) {
  const { conversations: store } = storesFor(api);
  const held = { ...useSnapshot(store), store };
  const [open, setOpen] = useState<Chat | null>(null);
  useEffect(() => {
    // The key of this device signs nothing for the names either.
    void store.rest((accounts, known) => bylinesOf(api.unsigned, accounts, known));
  }, [store, api]);
  return (
    // Whoever reads pictures signs for a reading pass, so the initials stand in their place.
    <PicturesContext value={null}>
      {open === null ? (
        <KeptChats api={api} held={held} leave={leave} open={setOpen} />
      ) : (
        <KeptThread api={api} held={held} chat={open} leave={() => setOpen(null)} />
      )}
    </PicturesContext>
  );
}

/** What a chat is called, with the handle of a person. */
function useNaming(api: AccountApi, { store, people }: Held): (chat: Chat) => TimelineByline {
  const intl = useIntl();
  return ({ place, group }) => {
    if (group === null) {
      const byline = people.get(place) ?? { kind: "unknown" };
      const { open: _, ...line } = bylineOf(byline, intl, () => ({ href: "", onPress: () => {} }));
      return line;
    }
    const members = store.members(place);
    const nameOf = namesIn(people, intl, [api.account, ...members]);
    return { name: groupTitle(group, members, nameOf, intl) };
  };
}

/** The heading, which takes the focus as the view comes, because no page change does it. */
function Heading({ children }: { children: string }) {
  const view = useRef<FocusTarget>(null);
  useEffect(() => focus(view.current), []);
  return (
    <View ref={view} tabIndex={-1}>
      <Text variant="headline" level={1}>
        {children}
      </Text>
    </View>
  );
}

function KeptChats({
  api,
  held,
  leave,
  open,
}: {
  api: AccountApi;
  held: Held;
  leave: () => void;
  open: (chat: Chat) => void;
}) {
  const intl = useIntl();
  const { store, phase, conversations } = held;
  const naming = useNaming(api, held);
  useSystemBack(leave, true);
  const chats = chatsOf(conversations, store.placeOf);
  return (
    <ActionScreen testID="kept-messages" back={leave}>
      <Heading>{intl.formatMessage({ id: "messages.title" })}</Heading>
      <Text>{intl.formatMessage({ id: "messages.kept.only" })}</Text>
      <OpeningState store={store} phase={phase} problem={null} />
      {phase === "ready" && chats.length === 0 && (
        <Text>{intl.formatMessage({ id: "messages.kept.none" })}</Text>
      )}
      {chats.length > 0 && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "messages.rule" })}
        </Text>
      )}
      {chats.map((chat) => {
        const byline = naming(chat);
        const who = isolate(byline.name);
        return (
          <Panel key={chat.place} gap="sm" testID="kept-chat">
            <BylineView byline={byline} />
            <Text variant="caption" tone="muted">
              {chat.at === null
                ? intl.formatMessage({ id: "messages.group.empty" })
                : intl.formatMessage({ id: "messages.last" }, { date: dateOf(chat.at) })}
            </Text>
            <View style={{ flexDirection: "row" }}>
              <PillButton
                label={intl.formatMessage({ id: "messages.kept.read" })}
                name={intl.formatMessage({ id: "messages.kept.readWith" }, { who })}
                onPress={() => open(chat)}
              />
            </View>
          </Panel>
        );
      })}
    </ActionScreen>
  );
}

function KeptThread({
  api,
  held,
  chat,
  leave,
}: {
  api: AccountApi;
  held: Held;
  chat: Chat;
  leave: () => void;
}) {
  const intl = useIntl();
  const { store, people } = held;
  const { place, group } = chat;
  const naming = useNaming(api, held);
  useSystemBack(leave, true);
  const { thread, scroll, earlier } = useLines(held, place);
  const { name } = naming(chat);
  const there = group === null ? undefined : store.namedIn(place, thread?.lines ?? []);
  const among = {
    own: api.account,
    nameOf: namesIn(people, intl, there),
    other: group === null ? place : null,
    founder: group?.founder ?? null,
  };
  return (
    <ActionScreen testID="kept-thread" back={leave} scroll={scroll}>
      <Heading>
        {group === null
          ? intl.formatMessage({ id: "messages.with" }, { name: isolate(name) })
          : name}
      </Heading>
      {thread === null ? (
        <OpeningState store={store} phase="loading" problem={null} />
      ) : (
        <Lines
          api={api}
          page={{ store, front: false, uploads: held.uploads, people }}
          thread={thread}
          earlier={earlier}
          among={among}
          stories={[]}
        />
      )}
    </ActionScreen>
  );
}
