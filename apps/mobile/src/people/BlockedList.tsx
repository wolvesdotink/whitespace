import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineByline } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { bylineOf, PEOPLE_LABELS, type Person, withBylines } from "./PeopleList";
import { pageHref } from "./routes";
import { useLeave } from "./useLeave";

type UnblockState =
  | { readonly kind: "idle" }
  | { readonly kind: "unblocking" }
  | { readonly kind: "failed"; readonly problem: Problem };

/**
 * The accounts this account blocks, newest block first, in pages. Each
 * row holds the name and handle (a link to the page) and an "Unblock"
 * button. No count anywhere: not in the link to this screen, not on it.
 */
export function BlockedList({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const { blockStore, announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(
    () =>
      new PagedList<Person>(async (cursor) => {
        const answer = await api.readBlocks(cursor);
        return answer.ok ? withBylines(api, answer.value) : answer;
      }),
  );
  const snapshot = useSnapshot(list);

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
                announcer.say("block.unblocked", { name: isolate(name) });
              }
              return result;
            }}
          />
        ),
      })),
    [snapshot.items, intl, linkTo, blockStore, announcer],
  );

  return (
    <View style={{ flex: 1 }} testID="blocked-list">
      <Timeline
        testID="blocked-timeline"
        startRef={start}
        header={
          <View style={{ gap: theme.space.xs }}>
            <Text variant="title" role="heading">
              {intl.formatMessage({ id: "block.listTitle" })}
            </Text>
            <Text tone="muted">{intl.formatMessage({ id: "block.listPrivate" })}</Text>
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
          body: intl.formatMessage({ id: "block.emptyBody" }),
        }}
        status={listStatus(snapshot, list, intl, PEOPLE_LABELS)}
        more={listMore(snapshot, list, intl, PEOPLE_LABELS)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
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
