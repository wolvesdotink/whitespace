import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useNewUntil } from "../money/NewDevice";
import { useLinkTo } from "../navigation/useLinkTo";
import { PageHeader } from "../page/PageHeader";
import { PicturePart } from "../page/PicturePart";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";
import { bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { type ListSnapshot, type Page, PagedList } from "../state/pagedList";
import { pictureOf } from "../state/pictures";
import { dateOf } from "../statements/sentences";
import { type AskedAction, AskedActions } from "./AskedActions";
import type { Entry, EntryLists, Membership, PagesApi, Pictured, Words } from "./api";
import { InvitationsPart, type Named } from "./InvitationsPart";
import { type HandOver, MemberPanel } from "./MemberPanel";
import type { Offers, RoleWords } from "./roles";
import { LIST_PATHS } from "./routes";
import { Section } from "./Section";
import { type Change, ChangeNotice, useChange } from "./useChange";
import { WordsPanel } from "./WordsPanel";

export const MEMBER_WORDS = {
  loading: "people.loading",
  // There is always a member, so no one reads this.
  empty: "people.emptyTitle",
  rule: "organisation.memberRule",
  more: "organisation.moreMembers",
  loadingMore: "people.loadingMore",
} as const;

/** Reads the profile of each account of a page for its row. */
export async function withNames<R extends string>(
  api: AccountApi,
  answer: Outcome<Page<Membership<R> & { readonly id?: string }>>,
): Promise<Outcome<Page<Named<R>>>> {
  if (!answer.ok) return answer;
  const { items, nextCursor } = answer.value;
  const bylines = await bylinesOf(
    api,
    items.map(({ account }) => account),
  );
  const named = items.map(({ id, account, ...member }): Named<R> => {
    const byline = bylines.get(account) ?? { kind: "unknown" };
    return { ...member, id: id ?? account, account, byline };
  });
  return { ok: true, value: { items: named, nextCursor } };
}

/** What an action of the bar can do to the screen. */
export type Tools<E, P> = {
  readonly change: Change;
  /** Ends the person's own membership. */
  readonly leave: () => void;
  /** Sends what takes the page from the person, and then shows `said`, which takes the name, in its place. */
  readonly end: (send: () => Promise<Outcome<null>>, said: MessageId) => void;
  /** Shows what a change made of the page, here and in the account's list. */
  readonly update: (edit: <T extends E>(current: T) => T) => void;
  /** The same for what only the page itself says. */
  readonly edit: (edit: (current: P) => P) => void;
  /** Move focus to the sentence of `note`, and to the heading of the members. */
  readonly toNote: () => void;
  readonly toMembers: () => void;
};

/**
 * One organisation or project as its members see it: what it is, the
 * account's own role, the members, and what that role may do. Everything
 * is read when the page opens and again after a change that failed.
 */
export function MemberScreen<R extends string, E extends Entry<R>, P extends E & Words & Pictured>({
  api,
  id,
  kind,
  requests,
  acting,
  lists,
  words,
  roles,
  invites,
  inviteNote,
  offers,
  handOver,
  note,
  editable,
  pictured,
  part,
  givesUp,
  getsMoney,
  actions,
}: {
  api: AccountApi;
  id: string;
  kind: PageKind;
  requests: PagesApi<R, E, P>;
  /** The organisation that is the member, if the person acts for one. Its own row then has no menu. */
  acting?: { readonly account: string; readonly name: string } | undefined;
  /** The lists that `storesFor` owns: they hear of all that the page learns. The same object while the screen is open. */
  lists: EntryLists<R, E>;
  /** `left` takes the name. */
  words: Readonly<Record<"loading" | "gone" | "left", MessageId>>;
  roles: RoleWords<R>;
  /**
   * The roles the person may invite with, lowest first; with none they do
   * not see the invitations. The same function while the screen is open.
   */
  invites: (page: P) => readonly R[];
  /** What an invitation tells of whoever sends it, or null where that is nothing new. */
  inviteNote?: (page: P) => MessageId | null;
  /** What the person may do to a member with a role, or to themselves. */
  offers: (page: P, member: R, self: boolean) => Offers<R>;
  handOver?: HandOver<R>;
  /** Who sees the page, or null where there is nothing to say. */
  note: (page: P, intl: IntlShape) => string | null;
  /** Who will see new words, for whoever may change them, otherwise null. */
  editable: (page: P) => MessageId | null;
  /** Whether the person may set the picture. */
  pictured: (page: P) => boolean;
  /** What only this kind of page has, between the note and the members. `edit` shows what a change made of the page. */
  part?: (page: P, change: Change, edit: (edit: (current: P) => P) => void) => ReactNode;
  /** One more sentence, which takes the name as `from`, for the question before the person lowers their own role to `role`, or null. */
  givesUp?: (role: R) => Promise<MessageId | null>;
  /** Whether a member accepted a share of the page's money, which no new device takes from them. */
  getsMoney?: (account: string) => Promise<boolean>;
  actions: (page: P, tools: Tools<E, P>) => readonly AskedAction[];
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const back = useLeave(LIST_PATHS[kind]);
  const { announcer } = storesFor(api);
  const newUntil = useNewUntil(api);
  // The member that the person is here, or acts for.
  const own = acting?.account ?? api.account;
  // A list of one: `PagedList` drops an answer that a newer read overtook,
  // and keeps a role changed here through a read that was under way.
  const [page] = useState(
    () =>
      new PagedList<P>(async () => {
        const answer = await requests.read(id);
        return answer.ok
          ? { ok: true, value: { items: [answer.value], nextCursor: null } }
          : answer;
      }),
  );
  const [members] = useState(
    () => new PagedList(async (cursor) => withNames(api, await requests.readMembers(id, cursor))),
  );
  const [invitations] = useState(
    () =>
      new PagedList(async (cursor) =>
        withNames(api, await requests.readSentInvitations(id, cursor)),
      ),
  );
  const [ended, setEnded] = useState<MessageId | null>(null);
  const { first, items } = useSnapshot(page);
  const shown = items[0];
  const noteStart = useRef<FocusTarget>(null);
  const membersStart = useRef<FocusTarget>(null);

  const read = useCallback(async () => {
    await page.refresh();
    const { first, items } = page.getSnapshot();
    if (isGone(first)) lists.member(id, own, null);
    const now = items[0];
    if (first.kind !== "ready" || now === undefined) return;
    lists.saw(own, now);
    void members.refresh();
    if (invites(now).length > 0) void invitations.refresh();
  }, [id, own, page, lists, members, invitations, invites]);
  useEffect(() => void read(), [read]);
  const change = useChange(read);

  // While a change stands as failed, its notice says why.
  const failedRead = first.kind === "error" && change.failed === null && (
    <ProblemNotice
      problem={first.problem}
      action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: () => void read() }}
    />
  );
  if (ended !== null || isGone(first)) {
    return (
      <ActionScreen testID={kind} back={back}>
        <Ended
          testID={`${kind}-ended`}
          text={
            ended !== null && shown !== undefined
              ? intl.formatMessage({ id: ended }, { name: isolate(shown.name) })
              : intl.formatMessage({ id: words.gone })
          }
        />
      </ActionScreen>
    );
  }
  if (shown === undefined) {
    return (
      <ActionScreen testID={kind} back={back}>
        {failedRead || (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: words.loading })}
          </Text>
        )}
      </ActionScreen>
    );
  }

  // Two organisations can have one name, so the website stands with it.
  const byline = (named: Named<R>) => ({
    ...bylineOf(named.byline, intl, (handle) => linkTo(pageHref(handle, named.account))),
    ...(named.byline.kind === "organisation" &&
      named.byline.website !== null && { handle: named.byline.website }),
  });
  const edit: Tools<E, P>["edit"] = (edit) => page.update(id, edit);
  const update: Tools<E, P>["update"] = (edit) => {
    page.update(id, edit);
    const now = page.getSnapshot().items[0];
    if (now !== undefined) lists.saw(own, now);
  };
  const setRole = (member: Named<R>, role: R) =>
    change.run(
      () => requests.setMemberRole(id, member.account, role),
      () => {
        const to = (account: string, given: R) => {
          members.update(account, (current) => ({ ...current, role: given }));
          if (account === own) page.update(id, (current) => ({ ...current, role: given }));
          lists.member(id, account, given);
        };
        const label = roles.name(role, intl);
        const name = isolate(byline(member).name);
        to(member.account, role);
        if (role === handOver?.role) {
          to(own, handOver.leaves);
          focus(membersStart.current);
          announcer.say(handOver.done, { name });
        } else if (member.account === own) {
          // The menu may leave with the rights.
          focus(membersStart.current);
          announcer.say("organisation.ownRoleChanged", { role: label });
        } else announcer.say("organisation.roleChanged", { name, role: label });
      },
    );
  const remove = (member: Named<R>) =>
    change.run(
      () => requests.removeMember(id, member.account),
      () => {
        members.filter((item) => item.id !== member.id);
        lists.member(id, member.account, null);
        focus(membersStart.current);
        announcer.say("organisation.removed", { name: isolate(byline(member).name) });
      },
    );
  const end: Tools<E, P>["end"] = (send, said) =>
    void change.run(send, () => {
      lists.member(id, own, null);
      setEnded(said);
    });
  const said = note(shown, intl);
  const picture = pictureOf(id, shown.picture, true);
  const warning = editable(shown);
  const offered = invites(shown);
  return (
    <ActionScreen
      testID={kind}
      back={back}
      actions={
        <>
          <ChangeNotice change={change} />
          <AskedActions
            change={change}
            name={shown.name}
            actions={actions(shown, {
              change,
              leave: () => end(() => requests.leave(id), words.left),
              end,
              update,
              edit,
              toNote: () => focus(noteStart.current),
              toMembers: () => focus(membersStart.current),
            })}
          />
        </>
      }
    >
      <PageHeader
        name={shown.name}
        avatar={picture}
        identifier={intl.formatMessage(
          { id: acting === undefined ? "organisations.ownRole" : "projects.acting.role" },
          {
            role: roles.name(shown.role, intl),
            organisation: isolate(acting?.name ?? ""),
          },
        )}
        description={shown.description}
        links={shown.links}
      />
      {said !== null && (
        <View ref={noteStart} tabIndex={-1} testID={`${kind}-note`}>
          <Text tone="muted">{said}</Text>
        </View>
      )}
      {failedRead}
      {pictured(shown) && (
        <Panel testID={`${kind}-picture`}>
          <PicturePart
            api={api}
            page={id}
            name={shown.name}
            {...picture}
            onChanged={(now) => page.update(id, (current) => ({ ...current, picture: now }))}
          />
        </Panel>
      )}
      {warning !== null && (
        <WordsPanel
          kind={kind}
          page={shown}
          warning={warning}
          change={change}
          send={(words, replaced) => requests.setWords(id, words, replaced)}
          saved={(now) => {
            page.update(id, () => now);
            lists.saw(own, now);
            announcer.say("organisation.wordsSaved");
          }}
        />
      )}
      {part?.(shown, change, edit)}
      {offered.length > 0 && (
        <InvitationsPart
          api={api}
          requests={requests}
          kind={kind}
          id={id}
          offered={offered}
          note={inviteNote?.(shown) ?? null}
          words={roles}
          invitations={invitations}
          change={change}
          byline={byline}
        />
      )}
      <Section title={intl.formatMessage({ id: "organisation.members" })} start={membersStart}>
        <PagedEntries list={members} words={MEMBER_WORDS} testID="members">
          {(member) => {
            const self = member.account === own;
            return (
              <MemberPanel
                key={member.id}
                byline={byline(member)}
                role={member.role}
                hidden={member.hidden === true}
                own={shown.role}
                website={member.byline.kind === "organisation" ? member.byline.website : null}
                self={acting === undefined && self}
                offered={offers(shown, member.role, self)}
                words={roles}
                from={shown.name}
                handOver={handOver}
                change={change}
                setRole={(role) => setRole(member, role)}
                remove={() => remove(member)}
                held={
                  getsMoney === undefined || newUntil === null
                    ? undefined
                    : { until: dateOf(newUntil), getsMoney: () => getsMoney(member.account) }
                }
                givesUp={givesUp}
              />
            );
          }}
        </PagedEntries>
      </Section>
    </ActionScreen>
  );
}

/** Whether the hub answered that the page is none of this account's. */
function isGone(first: ListSnapshot<never>["first"]): boolean {
  return first.kind === "error" && pageRefusal(first.problem) === "not_found";
}

/** Why nothing of the page shows any more. It takes focus: what had it is gone. */
function Ended({ text, testID }: { text: string; testID: string }) {
  const sentence = useRef<FocusTarget>(null);
  useEffect(() => focus(sentence.current), []);
  return (
    <View ref={sentence} tabIndex={-1} testID={testID}>
      <Panel>
        <Text>{text}</Text>
      </Panel>
    </View>
  );
}
