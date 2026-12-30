import { type LinkTarget, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useNavigation } from "expo-router";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { organisationPageHref } from "../organisations/routes";
import { listMore, listStatus } from "../page/lists";
import { BylineView, Timeline, type TimelineByline, type TimelineStatus } from "../page/Timeline";
import { projectPageHref } from "../projects/routes";
import type { AccountApi, PeopleList as ListKind } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  type Byline,
  type Person,
  storesFor,
  useSnapshot,
  withBylines,
} from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { pictureOf } from "../state/pictures";
import { OwnViews } from "../views/OwnViews";
import { FollowControl, StateNotice } from "./FollowControl";
import { pageHref } from "./routes";
import { useLeave } from "./useLeave";

/** What a list of accounts says while it reads. */
export const PEOPLE_LABELS = {
  loading: "people.loading",
  loadingMore: "people.loadingMore",
  loadMore: "people.loadMore",
} as const;

/**
 * Which list a `PeopleList` shows: one of the account's own lists of
 * follows, or the accounts that like one of its posts or live stories.
 */
export type PeopleSource =
  | { list: ListKind }
  | { list: "likers"; post: string }
  | { list: "likers"; story: string };

const LIKERS = {
  post: {
    title: "likers.title",
    total: "likers.total",
    private: "likers.private",
    emptyTitle: "likers.emptyTitle",
    emptyBody: "likers.emptyBody",
    gone: "likers.gone",
  },
  story: {
    title: "storyLikers.title",
    total: "storyLikers.total",
    private: "storyLikers.private",
    emptyTitle: "storyLikers.emptyTitle",
    emptyBody: "storyLikers.emptyBody",
    gone: "storyLikers.gone",
  },
} as const;

/**
 * One of the account's own lists, newest first, in pages: the accounts that
 * follow it, the ones it follows, or the ones that like one of its posts.
 * Only the account may read them, so only its own profile leads here; the
 * hub answers the likers of another account's post as if it were gone. Each
 * row leads to that account's page; a follower can be removed. Whether the
 * account follows someone belongs to the follow store: the list of followed
 * accounts follows its changes, so a page opened from the list and left
 * again cannot leave the list behind.
 *
 * The list of a story's likers is that of a post's without the number of
 * views, which stands in the viewer.
 *
 * The list of a post's likers shows how often the post was viewed and how
 * many accounts like it, which only the author sees, the latter from the page that arrived last. The hub still counts a
 * deleted account's like until its erasure ran, and leaves the account out
 * of the list, so its number can be larger than the rows for a while. Once
 * the last page arrived, the line says no more than the rows show, and at
 * none it gives way to the empty list, which says it once.
 */
export function PeopleList({ api, ...source }: { api: AccountApi } & PeopleSource) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const navigation = useNavigation();
  const nameless = intl.formatMessage({ id: "people.noProfile" });
  const kind = source.list;
  const { followStore, blockStore, ownPosts, announcer } = storesFor(api);
  // How many accounts like the post, from the page that arrived last; only
  // the author reads it.
  const [total, setTotal] = useState<number | null>(null);
  const [list] = useState(
    () =>
      new PagedList<Person>(async (cursor) => {
        if (source.list !== "likers") {
          const answer = await api.readPeople(source.list, cursor);
          return answer.ok ? withBylines(api, answer.value) : answer;
        }
        const answer =
          "story" in source
            ? await api.readStoryLikers(source.story, cursor)
            : await api.readLikers(source.post, cursor);
        if (!answer.ok) return answer;
        if (answer.value === null) {
          if ("story" in source) return { ok: false, problem: { kind: "story_gone" } };
          const { post } = source;
          // Not a post of this account: another account's, or one that is
          // gone. If it was one of the own posts, it leaves the profile too.
          // One that names its places may only be hidden, and stays there.
          ownPosts.filter(
            (item) => item.id !== post || (item.kind === "text" && item.places !== undefined),
          );
          return { ok: false, problem: { kind: "post_gone" } };
        }
        setTotal(answer.value.total);
        return withBylines(api, answer.value);
      }),
  );
  const snapshot = useSnapshot(list);
  // A refresh reads the views too.
  const [turn, setTurn] = useState(0);
  const start = useRef<FocusTarget>(null);
  useEffect(() => {
    if (kind !== "following") return;
    return followStore.onChange((account, on) => {
      if (on) return list.markStale();
      list.filter((person) => person.id !== account);
      // Only a row without a page unfollows here, and its focused button left with it.
      if (!navigation.isFocused()) return;
      focus(start.current);
    });
  }, [followStore, kind, list, navigation]);
  useEffect(
    () =>
      blockStore.onChange((account, on) => {
        if (!on) return;
        list.filter((person) => person.id !== account);
        // The like ended with the block, so the total is read again.
        if (kind === "likers") list.markStale();
      }),
    [blockStore, kind, list],
  );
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
            byline={personByline(person, intl, linkTo)}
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
          >
            {kind === "following" && holdsUnfollow(person) && (
              <>
                <StateNotice store={followStore} account={person.id} />
                <FollowControl
                  api={api}
                  account={person.id}
                  page={person.page?.kind}
                  name={
                    person.page
                      ? intl.formatMessage({ id: `people.${person.page.kind}` })
                      : nameless
                  }
                />
              </>
            )}
          </PersonRow>
        ),
      })),
    [snapshot.items, intl, linkTo, kind, api, list, announcer, followStore, nameless],
  );

  const likers = LIKERS["story" in source ? "story" : "post"];
  const title =
    kind === "followers"
      ? "people.followersTitle"
      : kind === "following"
        ? "people.followingTitle"
        : likers.title;
  const first = snapshot.first;
  const stated =
    total !== null && first.kind === "ready" && snapshot.more.kind === "end"
      ? Math.min(total, snapshot.items.length)
      : total;
  // Reading again cannot make a post the account's, or bring it back, so
  // its notice offers no retry.
  const status: TimelineStatus =
    first.kind === "error" &&
    (first.problem.kind === "post_gone" || first.problem.kind === "story_gone")
      ? { kind: "error", message: intl.formatMessage({ id: likers.gone }) }
      : listStatus(snapshot, list, intl, PEOPLE_LABELS);
  return (
    <View style={{ flex: 1 }} testID="people-list">
      <Timeline
        testID="people-timeline"
        startRef={start}
        header={
          <View style={{ gap: theme.space.xs }}>
            <Text variant="headline" role="heading">
              {intl.formatMessage({ id: title })}
            </Text>
            {source.list === "likers" ? (
              // As the profile's header: the numbers, then whom they are for.
              <>
                {"post" in source && (
                  <OwnViews api={api} kind="posts" id={source.post} turn={turn} />
                )}
                {stated !== null && stated > 0 && (
                  <Text variant="label" testID="likers-total">
                    {intl.formatMessage({ id: likers.total }, { count: stated })}
                  </Text>
                )}
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: likers.private })}
                </Text>
              </>
            ) : (
              <Text tone="muted">{intl.formatMessage({ id: "people.private" })}</Text>
            )}
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: title })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "users",
          title: intl.formatMessage({
            id: kind === "likers" ? likers.emptyTitle : "people.emptyTitle",
          }),
          body: intl.formatMessage({
            id:
              kind === "followers"
                ? "people.followersEmpty"
                : kind === "following"
                  ? "people.followingEmpty"
                  : likers.emptyBody,
          }),
        }}
        status={status}
        more={listMore(snapshot, list, intl, PEOPLE_LABELS)}
        refresh={{
          refreshing: snapshot.refreshing,
          onRefresh: () => {
            setTurn((n) => n + 1);
            void list.refresh();
          },
        }}
      />
      <BottomBar>
        <BackButton onPress={leave} />
      </BottomBar>
    </View>
  );
}

const PAGE_HREFS = { organisation: organisationPageHref, project: projectPageHref } as const;

/** Whether the row offers to unfollow: a closed account, or a page the hub does not give, has no page that does. */
function holdsUnfollow({ page, byline }: Person): boolean {
  return page ? page.name === null : byline.kind === "none";
}

/** The line that names a followed organisation or project, which leads to its page. */
function pageByline(
  id: string,
  { kind, name, picture }: NonNullable<Person["page"]>,
  intl: IntlShape,
  open: LinkTarget,
): TimelineByline {
  const what = intl.formatMessage({ id: `people.${kind}` });
  return name === null
    ? { name: what, open: { label: what, ...open } }
    : {
        // The space keeps the name apart from the word where both are read as one text.
        name: `${name} `,
        ...pictureOf(id, picture),
        handle: what,
        open: {
          label: intl.formatMessage({ id: "people.openPage" }, { name: isolate(name), what }),
          ...open,
        },
      };
}

/** The line that names an account of a list and leads to its page. */
export function personByline(
  { id, page, byline }: Person,
  intl: IntlShape,
  linkTo: ReturnType<typeof useLinkTo>,
): TimelineByline {
  return page
    ? pageByline(id, page, intl, linkTo(PAGE_HREFS[page.kind](id)))
    : bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, id)));
}

/** The name in it. */
export function personName({ page, byline }: Person, intl: IntlShape): string {
  return page
    ? (page.name ?? intl.formatMessage({ id: `people.${page.kind}` }))
    : nameOf(byline, intl);
}

/** The picture of an account, an organisation or a project in a list, or nothing. */
export const pictureOfPerson = ({ id, page, byline }: Person) =>
  page ? pictureOf(id, page.picture) : pictureOfByline(byline);

/** The picture of whom a line names, as a member to spread, or nothing. */
export function pictureOfByline(byline: Byline): ReturnType<typeof pictureOf> {
  switch (byline.kind) {
    case "profile":
      return pictureOf(byline.profile.account, byline.profile.picture);
    case "organisation":
      return pictureOf(byline.id, byline.picture);
    case "none":
    case "unknown":
      return {};
  }
}

/** The name an account shows under: its display name, or a stand-in when it has none. */
export function nameOf(byline: Byline, intl: IntlShape): string {
  const name =
    byline.kind === "profile"
      ? byline.profile.display_name.trim()
      : byline.kind === "organisation"
        ? byline.name
        : "";
  return name || intl.formatMessage({ id: "feed.unnamed" });
}

/**
 * The line that names an account of a list, leading to its page when it has a
 * handle, or with `openPage` when it is an organisation.
 */
export function bylineOf(
  byline: Byline,
  intl: IntlShape,
  open: (handle: string) => LinkTarget,
  openPage?: (organisation: string) => LinkTarget,
): TimelineByline {
  switch (byline.kind) {
    case "profile": {
      const { profile } = byline;
      const name = nameOf(byline, intl);
      return {
        name,
        ...pictureOfByline(byline),
        handle: intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle }),
        open: {
          label: intl.formatMessage(
            { id: "feed.openAuthor" },
            { name: isolate(name), handle: isolate(profile.handle) },
          ),
          ...open(profile.handle),
        },
      };
    }
    case "organisation":
      return openPage === undefined
        ? { name: byline.name, ...pictureOfByline(byline) }
        : pageByline(byline.id, byline, intl, openPage(byline.id));
    case "none":
      return { name: intl.formatMessage({ id: "people.noProfile" }) };
    case "unknown":
      return { name: nameOf(byline, intl) };
  }
}

type RemoveState =
  | { readonly kind: "idle" }
  | { readonly kind: "removing" }
  | { readonly kind: "failed"; readonly problem: Problem };

function PersonRow({
  byline,
  remove,
  children,
}: {
  byline: TimelineByline;
  children?: ReactNode;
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
      {children}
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
