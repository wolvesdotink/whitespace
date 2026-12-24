import { List, PillButton, Text } from "@whitespace/ui";
import { useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import type { FocusTarget } from "../components/focus";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { ThreadLines, useHeard, useThread } from "./ConversationScreen";
import { groupTitle, listed, namesIn, titleNamesAll } from "./group";
import { MessageField } from "./MessageField";
import { groupMembersHref, MESSAGES_PATH } from "./routes";
import { accountsIn, isLive, overOf } from "./store";
import { OpeningState, useOver } from "./useConversations";

/** What the people of a group wrote, oldest first, with the field below. */
export function GroupScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const leave = useLeave(MESSAGES_PATH);
  const linkTo = useLinkTo();
  const { page, thread, scroll, earlier } = useThread(api, id, api.account);
  const { store, front, phase, people, problem } = page;
  const one = page.conversations.find((conversation) => conversation.id === id);
  const group = one?.group ?? null;
  const members = one === undefined ? [] : store.members(id);
  const founder = group?.founder ?? null;
  const lines = thread?.lines ?? [];
  // Also those who left: their messages stay.
  const there = [api.account, founder ?? [], members, lines.flatMap(accountsIn)].flat();
  const nameOf = namesIn(people, intl, there);
  const among = { own: api.account, nameOf, other: null, founder };
  useHeard(api, thread, front, among);
  const top = useRef<FocusTarget>(null);
  // The field goes with the thread, which is read after the conversation changed.
  const read = thread !== null && one !== undefined;
  useOver(api, read ? (thread.open === null ? overOf(one) : null) : undefined, front, top);
  if (phase !== "ready" || thread === null || one === undefined || group === null) {
    const unknown = phase === "ready" && problem === null && one === undefined;
    return (
      <ActionScreen testID="group" back={leave} scroll={scroll}>
        {unknown ? (
          <Text>{intl.formatMessage({ id: "messages.group.unknown" })}</Text>
        ) : (
          <OpeningState
            store={store}
            phase={phase === "ready" && problem === null ? "loading" : phase}
            problem={problem}
          />
        )}
      </ActionScreen>
    );
  }
  const wrote = thread.lines.some(
    (line) => line.kind === "message" && line.account === api.account,
  );
  return (
    <ActionScreen
      testID="group"
      back={leave}
      scroll={scroll}
      actions={
        thread.open !== null && (
          <MessageField
            label={intl.formatMessage({ id: "messages.label" })}
            draft={id}
            store={store}
            send={(text) => store.send(id, text)}
          />
        )
      }
    >
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {groupTitle(group, members, nameOf, intl)}
        </Text>
      </View>
      {one.state === "new" ? (
        <Text aria-live="polite">{intl.formatMessage({ id: "messages.group.waiting" })}</Text>
      ) : (
        members.length > 0 &&
        !titleNamesAll(group, members) && (
          <Text variant="caption" tone="muted" testID="group-members">
            {intl.formatMessage(
              { id: "messages.group.members" },
              { names: listed(members, nameOf) },
            )}
          </Text>
        )
      )}
      {isLive(one) && (
        <PillButton
          label={intl.formatMessage({ id: "messages.group.manage" })}
          {...linkTo(groupMembersHref(id))}
        />
      )}
      {!wrote && !thread.earlier && thread.open !== null && (
        <View testID="messages-about">
          <List
            items={(["who", "where", "later"] as const).map((about) =>
              intl.formatMessage({ id: `messages.group.about.${about}` }),
            )}
          />
        </View>
      )}
      <ThreadLines
        api={api}
        page={page}
        thread={thread}
        earlier={earlier}
        among={among}
        stories={[]}
      />
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}
