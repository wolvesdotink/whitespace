import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useRouter } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineByline } from "../page/Timeline";
import type { AccountApi, PeopleList as ListKind } from "../session/controller";
import type { Problem } from "../session/problems";
import { type Byline, inBatches, storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { pageHref } from "./routes";
import { useLeave } from "./useLeave";

type Person = { readonly id: string; readonly byline: Byline };

const LABELS = {
  loading: "people.loading",
  loadingMore: "people.loadingMore",
  loadMore: "people.loadMore",
} as const;

/**
 * One of the account's own lists: the accounts that follow it, or the ones
 * it follows, newest follow first, in pages. Only the account may read
 * them, so only its own profile leads here. Each row leads to that
 * account's page; a follower can be removed. Whether the account follows
 * someone belongs to the follow store: the list of followed accounts
 * follows its changes, so a page opened from the list and left again
 * cannot leave the list behind.
 */
export function PeopleList({ api, list: kind }: { api: AccountApi; list: ListKind }) {
  const intl = useIntl();
  const theme = useTheme();
  const router = useRouter();
  const leave = useLeave();
  const [list] = useState(
    () =>
      new PagedList<Person>(async (cursor) => {
        const answer = await api.readPeople(kind, cursor);
        if (!answer.ok) return answer;
        const people: Person[] = [];
        // Each row needs the account's profile: a few lookups at once.
        const bylines = new Map<string, Byline>();
        await inBatches(answer.value.accounts, 4, async (account) => {
          const read = await api.readProfileOf(account);
          bylines.set(
            account,
            !read.ok
              ? { kind: "unknown" }
              : read.value === null
                ? { kind: "none" }
                : { kind: "profile", profile: read.value },
          );
        });
        for (const account of answer.value.accounts) {
          people.push({ id: account, byline: bylines.get(account) ?? { kind: "unknown" } });
        }
        return { ok: true, value: { items: people, nextCursor: answer.value.nextCursor } };
      }),
  );
  const snapshot = useSnapshot(list);
  const { followStore, announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  useEffect(() => {
    if (kind !== "following") return;
    // An unfollowed account leaves at once. A followed one comes with the
    // next read, when the list shows again.
    return followStore.onChange((account, on) => {
      if (on) list.markStale();
      else list.filter((person) => person.id !== account);
    });
  }, [followStore, kind, list]);
  useFocusEffect(
    useCallback(() => {
      void list.load();
    }, [list]),
  );

  const items = useMemo(
    () =>
      snapshot.items.map((person) => ({
        id: person.id,
        kind: "row" as const,
        row: (
          <PersonRow
            byline={bylineOf(person, intl, (handle) => router.push(pageHref(handle, person.id)))}
            {...(kind === "followers" && {
              remove: async (name: string) => {
                const answer = await api.removeFollower(person.id);
                if (answer.ok) {
                  list.filter((item) => item.id !== person.id);
                  // The focused question left with its row.
                  focus(start.current);
                  announcer.say("people.removed", { name: isolate(name) });
                }
                return answer;
              },
            })}
          />
        ),
      })),
    [snapshot.items, intl, router, kind, api, list, announcer],
  );

  const title = kind === "followers" ? "people.followersTitle" : "people.followingTitle";
  return (
    <View style={{ flex: 1 }} testID="people-list">
      <Timeline
        testID="people-timeline"
        startRef={start}
        header={
          <View style={{ gap: theme.space.xs }}>
            <Text variant="title" role="heading">
              {intl.formatMessage({ id: title })}
            </Text>
            <Text tone="muted">{intl.formatMessage({ id: "people.private" })}</Text>
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: title })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "users",
          title: intl.formatMessage({ id: "people.emptyTitle" }),
          body: intl.formatMessage({
            id: kind === "followers" ? "people.followersEmpty" : "people.followingEmpty",
          }),
        }}
        status={listStatus(snapshot, list, intl, LABELS)}
        more={listMore(snapshot, list, intl, LABELS)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

function bylineOf(person: Person, intl: IntlShape, open: (handle: string) => void): TimelineByline {
  const { byline } = person;
  switch (byline.kind) {
    case "profile": {
      const { profile } = byline;
      const name = profile.display_name.trim() || intl.formatMessage({ id: "feed.unnamed" });
      return {
        name,
        handle: intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle }),
        open: {
          label: intl.formatMessage(
            { id: "feed.openAuthor" },
            { name: isolate(name), handle: isolate(profile.handle) },
          ),
          onPress: () => open(profile.handle),
        },
      };
    }
    case "none":
      return { name: intl.formatMessage({ id: "people.noProfile" }) };
    case "unknown":
      return { name: intl.formatMessage({ id: "feed.unnamed" }) };
  }
}

type RemoveState =
  | { readonly kind: "idle" }
  | { readonly kind: "removing" }
  | { readonly kind: "failed"; readonly problem: Problem };

function PersonRow({
  byline,
  remove,
}: {
  byline: TimelineByline;
  remove?: (name: string) => Promise<{ ok: true } | { ok: false; problem: Problem }>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [state, setState] = useState<RemoveState>({ kind: "idle" });
  const run = async () => {
    if (remove === undefined) return;
    setState({ kind: "removing" });
    const answer = await remove(byline.name);
    if (!answer.ok) setState({ kind: "failed", problem: answer.problem });
  };
  return (
    <Panel gap="sm">
      <BylineView byline={byline} />
      {remove !== undefined &&
        (state.kind === "failed" ? (
          <ProblemNotice
            problem={state.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void run(),
            }}
          />
        ) : confirming ? (
          <Confirm
            question={intl.formatMessage(
              { id: "people.removeConfirm" },
              { name: isolate(byline.name) },
            )}
            confirmLabel={intl.formatMessage({ id: "people.remove" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void run()}
            onCancel={cancel}
            busy={state.kind === "removing"}
          />
        ) : (
          <View style={{ flexDirection: "row", gap: theme.space.sm }}>
            <PillButton
              ref={trigger}
              label={intl.formatMessage({ id: "people.remove" })}
              onPress={ask}
            />
          </View>
        ))}
    </Panel>
  );
}
