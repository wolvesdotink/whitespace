import { Notice, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { type ReactNode, useCallback, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { groupNameRoomOf } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { SearchPeople } from "../people/SearchPeople";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText, type PublicProfile } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { AskingButton } from "./AskingButton";
import { calledNextTo, groupTitle, namesIn, whyNotChanged } from "./group";
import { GROUP_OVER } from "./lines";
import { type GroupFailure, overOf } from "./store";
import { OpeningState, useConversations, useOver } from "./useConversations";

/** What did not work, and with whom. */
type Failed = GroupFailure & { readonly name: string };

/**
 * Who is in a group. Whoever started it brings people in, takes them out and
 * changes the name here, one at a time, and everybody can leave.
 */
export function GroupMembersScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(`/group/${id}`);
  const { announcer } = storesFor(api);
  const { store, front, phase, conversations, people, problem } = useConversations(
    api,
    api.account,
  );
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<Failed | null>(null);
  const top = useRef<FocusTarget>(null);
  // An answer can come after the person went back or on to another page, which it leaves alone.
  const onTop = useRef(false);
  useFocusEffect(
    useCallback(() => {
      onTop.current = true;
      return () => {
        onTop.current = false;
      };
    }, []),
  );
  const one = conversations.find((conversation) => conversation.id === id);
  const group = one?.group ?? null;
  const going = useConfirmation(one?.state);
  const over = one && overOf(one);
  useOver(api, over, front, top);
  if (phase !== "ready" || one === undefined || group === null || over) {
    return (
      <ActionScreen testID="group-members" back={leave}>
        {phase !== "ready" || problem !== null ? (
          <OpeningState store={store} phase={phase} problem={problem} />
        ) : (
          <View ref={top} tabIndex={-1}>
            <Text>
              {intl.formatMessage({
                id: over ? GROUP_OVER[over] : "messages.group.unknown",
              })}
            </Text>
          </View>
        )}
      </ActionScreen>
    );
  }
  const members = store.members(id);
  const there = [api.account, ...members];
  const nameOf = namesIn(people, intl, there);
  const called = (profile: PublicProfile) => calledNextTo(profile, people, intl, there);
  const own = group.founder === api.account;
  const title = groupTitle(group, members, nameOf, intl);

  /** Whether the hub took the change. */
  const run = async (name: string, change: () => Promise<GroupFailure | { id: string }>) => {
    setBusy(true);
    setFailed(null);
    const done = await change();
    setBusy(false);
    if ("id" in done) return true;
    setFailed({ ...done, name });
    return false;
  };
  /** Where focus goes when the button that asked is gone. */
  const land = () => {
    if (onTop.current) focus(top.current);
  };
  const invite = async (profile: PublicProfile) => {
    const name = called(profile);
    if (!(await run(name, () => store.invite(id, profile.account)))) return;
    announcer.say("messages.group.came", { name });
    land();
  };
  const expel = async (account: string) => {
    const name = nameOf(account);
    if (!(await run(name, () => store.expel(id, account)))) return false;
    announcer.say("messages.group.went", { name });
    land();
    return true;
  };
  const quit = async () => {
    if (!(await run("", () => store.leave(id)))) return;
    going.close();
    if (onTop.current) leave();
  };
  const bylineFor = (account: string): TimelineByline =>
    bylineOf(people.get(account) ?? { kind: "unknown" }, intl, (handle) =>
      linkTo(pageHref(handle, account)),
    );
  const notice = failed !== null && failed.failed !== "name" && (
    <Notice testID="group-failed" text={whyNotChanged(failed, failed.name, intl)} />
  );
  return (
    <ActionScreen
      testID="group-members"
      back={leave}
      actions={
        going.confirming ? (
          <Confirm
            question={intl.formatMessage({
              id: own ? "messages.group.leaveOwnConfirm" : "messages.group.leaveConfirm",
            })}
            confirmLabel={intl.formatMessage({ id: "messages.group.leave" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            busy={busy}
            refused={notice}
            onConfirm={() => void quit()}
            onCancel={going.cancel}
          />
        ) : (
          <>
            {notice}
            <PillButton
              ref={going.trigger}
              label={intl.formatMessage({ id: "messages.group.leave" })}
              disabled={busy || one.state !== "open"}
              onPress={() => {
                setFailed(null);
                going.ask();
              }}
            />
          </>
        )
      }
    >
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {title}
        </Text>
      </View>
      {group.full && (
        <Notice testID="group-full" text={intl.formatMessage({ id: "messages.group.full" })} />
      )}
      <Text variant="label" role="heading">
        {intl.formatMessage({ id: "messages.group.people" })}
      </Text>
      <View role="list">
        {members.map((account) => (
          <Member
            key={account}
            byline={bylineFor(account)}
            name={nameOf(account)}
            last={members.length === 1}
            founder={account === group.founder}
            {...(own && one.state === "open" && { busy, remove: () => expel(account) })}
          />
        ))}
      </View>
      <Text>
        {intl.formatMessage({
          id: own
            ? "messages.group.rulesOwn"
            : group.thread === undefined
              ? "messages.group.rules"
              : "messages.group.rulesThread",
        })}
      </Text>
      {own && one.state === "open" && (
        <>
          <Rename
            key={group.name}
            name={group.name ?? ""}
            busy={busy}
            wrong={failed?.failed === "name"}
            change={async (name) => {
              if (!(await run("", () => store.rename(id, name)))) return;
              const said = { name: nameOf(api.account), group: isolate(name) };
              announcer.say("messages.group.ownNamed", said);
              land();
            }}
          />
          <Text variant="label" role="heading">
            {intl.formatMessage({ id: "messages.group.bringIn" })}
          </Text>
          <SearchPeople
            api={api}
            onSearch={() => {}}
            below={<></>}
            act={(profile) =>
              profile.account === api.account ? null : members.includes(profile.account) ? (
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: "messages.group.isIn" })}
                </Text>
              ) : (
                <AskingButton
                  label={intl.formatMessage({ id: NAMED_LABELS.addToGroup.label })}
                  name={intl.formatMessage(
                    { id: NAMED_LABELS.addToGroup.name },
                    { name: called(profile) },
                  )}
                  busy={busy}
                  onPress={() => void invite(profile)}
                />
              )
            }
          />
        </>
      )}
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}

function Member({
  byline,
  name,
  last,
  founder,
  busy = false,
  remove,
}: {
  byline: TimelineByline;
  /** What sentences call them. */
  name: string;
  /** Whether nobody else is in the group with this account. */
  last: boolean;
  founder: boolean;
  busy?: boolean;
  /** Says whether they are out. */
  remove?: () => Promise<boolean>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { confirming, ask, cancel, close, trigger } = useConfirmation();
  let action: ReactNode = null;
  if (remove !== undefined && confirming) {
    action = (
      <Confirm
        question={intl.formatMessage(
          { id: last ? "messages.group.removeLastConfirm" : "messages.group.removeConfirm" },
          { name },
        )}
        confirmLabel={intl.formatMessage({ id: "messages.group.remove" })}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        busy={busy}
        inScroll
        onConfirm={async () => {
          if (await remove()) close();
          // Back to the button that asked.
          else cancel();
        }}
        onCancel={cancel}
      />
    );
  } else if (remove !== undefined) {
    action = (
      <PillButton
        ref={trigger}
        label={intl.formatMessage({ id: NAMED_LABELS.removeFromGroup.label })}
        name={intl.formatMessage({ id: NAMED_LABELS.removeFromGroup.name }, { name })}
        disabled={busy}
        onPress={ask}
      />
    );
  }
  return (
    <View
      role="listitem"
      testID="member"
      style={{ gap: theme.space.xs, paddingVertical: theme.space.sm }}
    >
      <BylineView byline={byline} />
      {founder && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "messages.group.founder" })}
        </Text>
      )}
      {action}
    </View>
  );
}

function Rename({
  name,
  busy,
  wrong,
  change,
}: {
  name: string;
  busy: boolean;
  /** The core refused the text. */
  wrong: boolean;
  change: (name: string) => Promise<void>;
}) {
  const intl = useIntl();
  const [text, setText] = useState(name);
  const room = groupNameRoomOf(text);
  const next = constructText(text);
  useUnloadGuard(next !== name);
  return (
    <Panel gap="md">
      <TextField
        testID="group-name"
        label={intl.formatMessage({ id: "messages.group.name" })}
        hint={intl.formatMessage({ id: "messages.group.renameHint" })}
        value={text}
        onChangeText={setText}
        {...((wrong || room.kind === "over") && {
          error: intl.formatMessage({ id: "messages.group.error.name" }),
        })}
      />
      <AskingButton
        label={intl.formatMessage({ id: "messages.group.rename" })}
        busy={busy}
        off={next === "" || next === name || room.kind === "over"}
        onPress={() => void change(next)}
      />
    </Panel>
  );
}
