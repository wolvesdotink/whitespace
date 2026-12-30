import type { MessageId } from "@whitespace/i18n";
import { List, Notice, PillButton, Text, useTheme } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { AskWhoItIs, askedOf, CameBackMark, useWhoAsked } from "./CameBack";
import { ThreadLines, useHeard, useThread } from "./ConversationScreen";
import { AskToGoOn, GoOnAnew } from "./GoingOn";
import { groupTitle, listed, namesIn, titleNamesAll } from "./group";
import { MessageWriter } from "./MessagePhoto";
import { groupHref, groupMembersHref, MESSAGES_PATH, reportMessagesHref } from "./routes";
import { isLive, isLost, overOf } from "./store";
import { GroupOfThread, ThreadBar, useMore } from "./ThreadBar";
import { OpeningState, useOver } from "./useConversations";

/**
 * What the people of a group wrote, oldest first, with the field below. A group
 * that goes on in a new one for this device shows there, with the lines of both.
 */
export function GroupScreen({ api, id: asked }: { api: AccountApi; id: string }) {
  const { announcer, conversations } = storesFor(api);
  const id = conversations.goesOnIn(asked);
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave(MESSAGES_PATH);
  const linkTo = useLinkTo();
  const router = useRouter();
  const { page, thread, scroll, earlier } = useThread(api, id, api.account);
  const { store, front, phase, people, problem } = page;
  const one = page.conversations.find((conversation) => conversation.id === id);
  const group = one?.group ?? null;
  const members = one === undefined ? [] : store.members(id);
  const founder = group?.founder ?? null;
  const lines = thread?.lines ?? [];
  const nameOf = namesIn(people, intl, store.namedIn(id, lines));
  const among = { own: api.account, nameOf, other: null, founder };
  useHeard(api, thread, front, among);
  const top = useRef<FocusTarget>(null);
  const more = useMore();
  // The field goes with the thread, which is read after the conversation changed.
  const read = thread !== null && one !== undefined;
  useOver(api, read ? (thread.open === null ? overOf(one) : null) : undefined, front, top);
  const missing = store.missing(id);
  const asks = store.asksAbout(id).flatMap((account) => {
    const asked = askedOf(store, id, account, nameOf);
    return asked === null ? [] : [asked];
  });
  const question = useWhoAsked(api, read ? (asks[0] ?? null) : undefined, front, top);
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
  const title = groupTitle(group, members, nameOf, intl);
  const pictured = members.flatMap((account) => people.get(account) ?? []);
  const wrote = thread.lines.some(
    (line) => line.kind === "message" && line.account === api.account,
  );
  const others = thread.lines.some(
    (line) => line.kind === "message" && line.account !== api.account,
  );
  // The hub takes a report from who is in the group alone.
  const out = one.state === "left" || one.state === "ended" || one.state === "gone";
  const told = [...members, ...missing].flatMap((account) => {
    const back = asks.some((one) => one.account === account) ? null : store.cameBack(account);
    return back === null ? [] : [{ account, at: back.at }];
  });
  const say = (id: MessageId, name = "") => {
    announcer.say(id, { name });
    refocus(top.current);
  };
  /** The person asked for a new group, and `next` is the one there is now. */
  const goneOn = (next: string) => {
    const state = store.getSnapshot().conversations.find((each) => each.id === next)?.state;
    // Somebody else was first, and theirs asks on a page of its own.
    if (state === "asking") router.replace(groupHref(next));
    // It goes on here again, or says on the page that it waits.
    else if (next === id || state === "new") refocus(top.current);
    else say("messages.goesOn");
  };
  return (
    <ActionScreen
      testID="group"
      back={leave}
      bar={
        <ThreadBar
          more={
            isLive(one) || (others && !out)
              ? {
                  state: more,
                  actions: (
                    <>
                      {isLive(one) && (
                        <PillButton
                          label={intl.formatMessage({ id: "messages.group.manage" })}
                          {...linkTo(groupMembersHref(id))}
                        />
                      )}
                      {others && !out && (
                        <PillButton
                          label={intl.formatMessage({ id: "report.messagesTitle" })}
                          {...linkTo(reportMessagesHref(id))}
                        />
                      )}
                    </>
                  ),
                }
              : undefined
          }
        >
          <GroupOfThread title={title} people={pictured} />
        </ThreadBar>
      }
      scroll={scroll}
      actions={
        thread.open !== null ? (
          <MessageWriter api={api} store={store} place={id} name={null} open={id} />
        ) : (
          isLost(one) && <GoOnAnew store={store} id={id} nameOf={nameOf} onDone={goneOn} />
        )
      }
    >
      <View ref={top} tabIndex={-1} style={{ paddingTop: theme.space.md }}>
        <Text variant="title" level={1} align="center">
          {title}
        </Text>
      </View>
      {one.state === "new" ? (
        <Text aria-live="polite">
          {intl.formatMessage({
            id: one.replaces ? "messages.group.goOn.waiting" : "messages.group.waiting",
          })}
        </Text>
      ) : one.state === "open" && members.length === 0 ? (
        // Only the messages about a request go on without anybody else.
        <Text aria-live="polite">{intl.formatMessage({ id: "messages.group.alone" })}</Text>
      ) : (
        members.length > 0 &&
        !titleNamesAll(group, members) && (
          <Text variant="caption" tone="muted" testID="group-members" align="center">
            {intl.formatMessage(
              { id: "messages.group.members" },
              { names: listed(members, nameOf) },
            )}
          </Text>
        )
      )}
      {missing.length > 0 && isLive(one) && (
        <Text variant="caption" tone="muted" testID="group-missing">
          {intl.formatMessage({ id: "messages.missing" }, { names: listed(missing, nameOf) })}
        </Text>
      )}
      {one.leftOut !== undefined && isLive(one) && (
        <Notice
          testID="group-left-out"
          text={intl.formatMessage({ id: "messages.leftOut" }, { date: dateOf(one.leftOut) })}
        />
      )}
      {told.map(({ account, at }) => (
        <CameBackMark key={account} account={account} at={at} people={people} nameOf={nameOf} />
      ))}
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
      {thread.asking !== null && (
        <AskToGoOn
          store={store}
          id={thread.asking}
          among={among}
          onAnswer={(on) => say(on ? "messages.asking.goesOn" : "messages.group.over.left")}
        />
      )}
      {asks.map((asked, index) => (
        <AskWhoItIs
          key={asked.account}
          store={store}
          asked={asked}
          top={index === 0 ? question : null}
          onYes={() => announcer.say("messages.cameBack.said", { name: nameOf(asked.account) })}
        />
      ))}
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}
