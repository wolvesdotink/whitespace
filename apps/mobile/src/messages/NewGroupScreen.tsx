import { Notice, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useIsFocused, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { groupNameRoomOf } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { SearchPeople } from "../people/SearchPeople";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText, type PublicProfile } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { AskingButton } from "./AskingButton";
import { calledNextTo, namesIn, whyNotStarted } from "./group";
import { groupHref, MESSAGES_PATH } from "./routes";
import type { GroupFailure } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/** A person on this page is no link: it would leave the page. */
const noLink = () => ({ href: "", onPress: () => {} });

/** Starts a group: whom it is with, and what it is called. */
export function NewGroupScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const router = useRouter();
  const leave = useLeave(MESSAGES_PATH);
  const { announcer } = storesFor(api);
  const { store, phase, people: named, problem } = useConversations(api, api.account);
  const [chosen, setChosen] = useState<ReadonlyMap<string, PublicProfile>>(new Map());
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<GroupFailure | null>(null);
  const [started, setStarted] = useState<string | null>(null);
  const people = useRef<FocusTarget>(null);
  useUnloadGuard(started === null && (chosen.size > 0 || name.trim() !== ""));
  // The answer can come after the person went back or on to another page. The
  // group then opens in place of this page alone, once it shows again.
  const focused = useIsFocused();
  useEffect(() => {
    if (focused && started !== null) router.replace(groupHref(started));
  }, [focused, started, router]);
  const room = groupNameRoomOf(name);
  const all = new Map(named);
  for (const [account, profile] of chosen) all.set(account, { kind: "profile", profile });
  const there = [api.account, ...chosen.keys()];
  const called = (profile: PublicProfile) => calledNextTo(profile, all, intl, there);

  const change = (profile: PublicProfile) => {
    const next = new Map(chosen);
    const added = !next.delete(profile.account);
    if (added) next.set(profile.account, profile);
    setChosen(next);
    setFailure(null);
    const said = added ? "messages.group.added" : "messages.group.removed";
    announcer.say(said, { name: called(profile) });
  };
  /** `then` runs for the button that goes with the press. */
  const button = (profile: PublicProfile, then = () => {}) => {
    const words = chosen.has(profile.account)
      ? NAMED_LABELS.removeFromGroup
      : NAMED_LABELS.addToGroup;
    return (
      <PillButton
        label={intl.formatMessage({ id: words.label })}
        name={intl.formatMessage({ id: words.name }, { name: called(profile) })}
        disabled={busy}
        onPress={() => {
          change(profile);
          then();
        }}
      />
    );
  };
  const start = async () => {
    setBusy(true);
    setFailure(null);
    const text = constructText(name);
    const answer = await store.startGroup([...chosen.keys()], text === "" ? null : text);
    if ("id" in answer) return setStarted(answer.id);
    setBusy(false);
    setFailure(answer);
  };
  const wrongName = room.kind === "over" || failure?.failed === "name";
  return (
    <ActionScreen
      testID="new-group"
      back={leave}
      actions={
        <>
          {failure !== null && failure.failed !== "name" && (
            <Notice
              testID="group-failed"
              text={whyNotStarted(failure, namesIn(all, intl, there), intl)}
            />
          )}
          <AskingButton
            variant="primary"
            label={intl.formatMessage({
              id: busy ? "messages.group.starting" : "messages.group.start",
            })}
            busy={busy}
            off={phase !== "ready" || chosen.size < 2 || room.kind === "over"}
            onPress={() => void start()}
          />
        </>
      }
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "messages.group.new" })}
      </Text>
      <Text>{intl.formatMessage({ id: "messages.group.intro" })}</Text>
      <OpeningState store={store} phase={phase} problem={problem} />
      <TextField
        testID="group-name"
        label={intl.formatMessage({ id: "messages.group.name" })}
        hint={intl.formatMessage({ id: "messages.group.nameHint" })}
        value={name}
        onChangeText={(text) => {
          setName(text);
          setFailure(null);
        }}
        {...(wrongName && {
          error: intl.formatMessage({ id: "messages.group.error.name" }),
        })}
      />
      <Panel gap="md" testID="chosen">
        <View ref={people} tabIndex={-1}>
          <Text variant="label" role="heading">
            {intl.formatMessage({ id: "messages.group.chosen" })}
          </Text>
        </View>
        {[...chosen.values()].map((profile) => {
          const { open: _, ...line } = bylineOf({ kind: "profile", profile }, intl, noLink);
          return (
            <View key={profile.account} style={{ gap: theme.space.xs }}>
              <BylineView byline={line} />
              {button(profile, () => focus(people.current))}
            </View>
          );
        })}
        {chosen.size < 2 && (
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "messages.group.two" })}
          </Text>
        )}
      </Panel>
      <SearchPeople
        api={api}
        onSearch={() => {}}
        below={<></>}
        act={(profile) => (profile.account === api.account ? null : button(profile))}
      />
    </ActionScreen>
  );
}
