import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { FormButtons } from "../members/form";
import {
  type Change,
  ChangeNotice,
  HANDLE_REFUSALS,
  useChange,
  useEntered,
  useRefusedField,
} from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { useConfirmation } from "../onboarding/Confirm";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineByline } from "../page/Timeline";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { type Person, storesFor, useSnapshot, withBylines } from "../state/accountStores";
import { BlockStore } from "../state/blocks";
import { PagedList } from "../state/pagedList";
import { bylineOf, nameOf, PEOPLE_LABELS } from "./PeopleList";
import { profileByHandle } from "./resolvePage";
import { pageHref } from "./routes";
import { useLeave } from "./useLeave";

type UnblockState =
  | { readonly kind: "idle" }
  | { readonly kind: "unblocking" }
  | { readonly kind: "failed"; readonly problem: Problem };

const OWN = {
  about: "block.listPrivate",
  empty: "block.emptyBody",
  blocked: "block.blocked",
  unblocked: "block.unblocked",
} as const;
const VOICE = {
  about: "block.voiceAbout",
  empty: "block.voiceEmpty",
  blocked: "block.voiceBlocked",
  unblocked: "block.voiceUnblocked",
} as const;

/**
 * The accounts this account blocks, or `organisation`, of which it is an admin
 * or owner, newest block first, in pages. Each row holds the name and handle (a
 * link to the page) and an "Unblock" button. A person blocks on an account's
 * page; for an organisation, by handle above the list. No count anywhere: not
 * in the link to this screen, not on it.
 */
export function BlockedList({ api, organisation }: { api: AccountApi; organisation?: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave("/account");
  const stores = storesFor(api);
  const { announcer } = stores;
  const [blocks] = useState(() => (organisation === undefined ? api : api.blocksOf(organisation)));
  const [blockStore] = useState(() =>
    blocks === api ? stores.blockStore : new BlockStore(blocks),
  );
  const says = organisation === undefined ? OWN : VOICE;
  const start = useRef<FocusTarget>(null);
  const [list] = useState(
    () =>
      new PagedList<Person>(async (cursor) => {
        const answer = await blocks.readBlocks(cursor);
        return answer.ok ? withBylines(api, answer.value) : answer;
      }),
  );
  const snapshot = useSnapshot(list);
  const change = useChange(useCallback(() => void list.refresh(), [list]));

  useFocusEffect(
    useCallback(() => {
      void list.load();
    }, [list]),
  );

  useEffect(
    () =>
      blockStore.onChange((account, on) => {
        if (on) list.markStale();
        else list.filter((person) => person.id !== account);
      }),
    [blockStore, list],
  );

  const items = useMemo(
    () =>
      snapshot.items.map((person) => ({
        id: person.id,
        kind: "row" as const,
        row: (
          <BlockedRow
            byline={bylineOf(person.byline, intl, (handle) => linkTo(pageHref(handle, person.id)))}
            unblock={async (name: string) => {
              const result = await blockStore.change(person.id, false);
              if (result.ok) {
                focus(start.current);
                announcer.say(says.unblocked, { name: isolate(name) });
              }
              return result;
            }}
          />
        ),
      })),
    [snapshot.items, intl, linkTo, blockStore, announcer, says],
  );

  return (
    <View style={{ flex: 1 }} testID="blocked-list">
      <Timeline
        testID="blocked-timeline"
        startRef={start}
        header={
          <View style={{ gap: theme.space.xs }}>
            <Text variant="headline" role="heading">
              {intl.formatMessage({ id: "block.listTitle" })}
            </Text>
            <Text tone="muted">{intl.formatMessage({ id: says.about })}</Text>
            {organisation !== undefined && (
              <BlockByHandle
                api={api}
                change={change}
                block={(account) => blocks.setBlock(account, true)}
                blocked={(name) => {
                  void list.refresh();
                  announcer.say(says.blocked, { name: isolate(name) });
                }}
              />
            )}
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: "block.listTitle" })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "users",
          title: intl.formatMessage({ id: "block.emptyTitle" }),
          body: intl.formatMessage({ id: says.empty }),
        }}
        status={listStatus(snapshot, list, intl, PEOPLE_LABELS)}
        more={listMore(snapshot, list, intl, PEOPLE_LABELS)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar>
        <ChangeNotice change={change} />
        <BackButton onPress={leave} />
      </BottomBar>
    </View>
  );
}

/** Where an admin or owner names the account that the organisation blocks. */
function BlockByHandle({
  api,
  change,
  block,
  blocked,
}: {
  api: AccountApi;
  change: Change;
  block: (account: string) => Promise<Outcome<null>>;
  blocked: (name: string) => void;
}) {
  const intl = useIntl();
  const { confirming: asking, ask, cancel, trigger } = useConfirmation();
  const [handle, setHandle] = useEntered(change, "");
  const { ref, ...field } = useRefusedField(change, HANDLE_REFUSALS);
  useEffect(() => {
    if (asking) focus(ref.current);
  }, [asking, ref]);
  const label = intl.formatMessage({ id: "block.voiceBlock" });
  if (!asking) {
    return <PillButton ref={trigger} label={label} onPress={ask} disabled={change.busy} />;
  }
  const send = () =>
    change.run(
      async (): Promise<Outcome<string>> => {
        const found = await profileByHandle(api, handle, "organisation");
        if (!found.ok) return found;
        const done = await block(found.value.account);
        const name = nameOf({ kind: "profile", profile: found.value }, intl);
        return done.ok ? { ok: true, value: name } : done;
      },
      (name) => {
        setHandle("");
        cancel();
        blocked(name);
      },
    );
  return (
    <Panel gap="lg" testID="block-form">
      <TextField
        {...field}
        ref={ref}
        testID="block-handle"
        label={intl.formatMessage({ id: "organisation.inviteHandle" })}
        hint={intl.formatMessage({ id: "block.voiceHint" })}
        value={handle}
        onChangeText={setHandle}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        autoComplete="off"
        disabled={change.busy}
      />
      <FormButtons
        label={intl.formatMessage({ id: "block.block" })}
        send={() => void send()}
        change={change}
        cancel={cancel}
      />
    </Panel>
  );
}

function BlockedRow({
  byline,
  unblock,
}: {
  byline: TimelineByline;
  unblock: (name: string) => Promise<{ ok: true } | { ok: false; problem: Problem | null }>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [state, setState] = useState<UnblockState>({ kind: "idle" });
  const retry = useRef<FocusTarget>(null);
  const failed = state.kind === "failed";
  useEffect(() => {
    if (failed) refocus(retry.current);
  }, [failed]);
  // A second press can arrive before the button shows as disabled.
  const running = useRef(false);
  const run = async () => {
    if (running.current) return;
    running.current = true;
    setState({ kind: "unblocking" });
    const answer = await unblock(byline.name);
    running.current = false;
    if (answer.ok) return;
    // No problem: an open page of the account has its own unblock out, and nothing was sent.
    setState(
      answer.problem === null ? { kind: "idle" } : { kind: "failed", problem: answer.problem },
    );
  };

  return (
    <Panel gap="sm">
      <BylineView byline={byline} />
      {state.kind === "failed" ? (
        <ProblemNotice
          problem={state.problem}
          action={{
            ref: retry,
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void run(),
          }}
        />
      ) : (
        <View style={{ flexDirection: "row", gap: theme.space.sm }}>
          <PillButton
            label={intl.formatMessage({
              id: state.kind === "unblocking" ? "block.unblocking" : "block.unblock",
            })}
            onPress={() => void run()}
            disabled={state.kind === "unblocking"}
          />
        </View>
      )}
    </Panel>
  );
}
