import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { PageHeader } from "../page/PageHeader";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { type ListSnapshot, type Page, PagedList } from "../state/pagedList";
import type { Membership, Organisation, Role } from "./api";
import { InvitationsPart } from "./InvitationsPart";
import { MemberPanel } from "./MemberPanel";
import { manages, roleName } from "./roles";
import { Section } from "./Section";
import { ChangeNotice, useChange } from "./useChange";

/** A member, or an invited account, with what names it. */
export type Named = { readonly id: string; readonly account: string; readonly role: Role } & {
  readonly byline: Byline;
};

const WORDS = {
  loading: "people.loading",
  // An organisation always has a member, so no one reads this.
  empty: "people.emptyTitle",
  more: "organisation.moreMembers",
  loadingMore: "people.loadingMore",
} as const;

/** Reads the profile of each account of a page for its row. */
async function withNames(
  api: AccountApi,
  answer: Outcome<Page<Membership & { readonly id?: string }>>,
): Promise<Outcome<Page<Named>>> {
  if (!answer.ok) return answer;
  const { items, nextCursor } = answer.value;
  const bylines = await bylinesOf(
    api,
    items.map(({ account }) => account),
  );
  const named = items.map(({ id, account, role }): Named => {
    const byline = bylines.get(account) ?? { kind: "unknown" };
    return { id: id ?? account, account, role, byline };
  });
  return { ok: true, value: { items: named, nextCursor } };
}

/**
 * One organisation as its members see it: what it is, the account's own
 * role, the members, and what that role may do. Everything is read when
 * the page opens and again after a refusal, since the hub then knows
 * something the page does not, such as a role lost meanwhile.
 */
export function OrganisationScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const { organisations, announcer } = storesFor(api);
  // A list of one: `PagedList` drops an answer that a newer read overtook,
  // and keeps a role changed here through a read that was under way.
  const [organisation] = useState(
    () =>
      new PagedList<Organisation>(async () => {
        const answer = await api.readOrganisation(id);
        return answer.ok
          ? { ok: true, value: { items: [answer.value], nextCursor: null } }
          : answer;
      }),
  );
  const [members] = useState(
    () => new PagedList<Named>(async (cursor) => withNames(api, await api.readMembers(id, cursor))),
  );
  const [invitations] = useState(
    () =>
      new PagedList<Named>(async (cursor) =>
        withNames(api, await api.readSentInvitations(id, cursor)),
      ),
  );
  const [left, setLeft] = useState(false);
  const { first, items } = useSnapshot(organisation);
  const shown = items[0];
  const membersStart = useRef<FocusTarget>(null);

  const read = useCallback(async () => {
    await organisation.refresh();
    const { first, items } = organisation.getSnapshot();
    if (isGone(first)) organisations.filter((entry) => entry.id !== id);
    const now = items[0];
    if (first.kind !== "ready" || now === undefined) return;
    organisations.update(id, (entry) => ({ ...entry, name: now.name, role: now.role }));
    void members.refresh();
    if (manages(now.role)) void invitations.refresh();
  }, [id, organisation, organisations, members, invitations]);
  useEffect(() => void read(), [read]);
  const change = useChange(read);
  const { busy, failed } = change;
  const { confirming, ask, cancel, trigger } = useConfirmation(failed);

  const back = (
    <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
  );
  const failedRead = first.kind === "error" && (
    <ProblemNotice
      problem={first.problem}
      action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: () => void read() }}
    />
  );
  if (left || isGone(first)) {
    return (
      <ActionScreen testID="organisation">
        {back}
        <Ended
          text={
            left && shown !== undefined
              ? intl.formatMessage({ id: "organisation.left" }, { name: isolate(shown.name) })
              : intl.formatMessage({ id: "organisations.error.gone" })
          }
        />
      </ActionScreen>
    );
  }
  if (shown === undefined) {
    return (
      <ActionScreen testID="organisation">
        {back}
        {failedRead || (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "organisation.loading" })}
          </Text>
        )}
      </ActionScreen>
    );
  }

  const byline = (named: Named) =>
    bylineOf(named.byline, intl, (handle) => linkTo(pageHref(handle, named.account)));
  const setRole = (member: Named, role: Role) =>
    change.run(
      () => api.setMemberRole(id, member.account, role),
      () => {
        members.update(member.id, (current) => ({ ...current, role }));
        const label = roleName(role, intl);
        if (member.account === api.account) {
          organisation.update(id, (current) => ({ ...current, role }));
          organisations.update(id, (current) => ({ ...current, role }));
          // The menu may leave with the rights.
          focus(membersStart.current);
          announcer.say("organisation.ownRoleChanged", { role: label });
        } else {
          const name = isolate(byline(member).name);
          announcer.say("organisation.roleChanged", { name, role: label });
        }
      },
    );
  const remove = (member: Named) =>
    change.run(
      () => api.removeMember(id, member.account),
      () => {
        members.filter((item) => item.id !== member.id);
        focus(membersStart.current);
        announcer.say("organisation.removed", { name: isolate(byline(member).name) });
      },
    );
  const end = () =>
    change.run(
      () => api.leaveOrganisation(id),
      () => {
        organisations.filter((entry) => entry.id !== id);
        setLeft(true);
      },
    );
  return (
    <ActionScreen
      testID="organisation"
      actions={
        <>
          <ChangeNotice change={change} />
          {confirming ? (
            <Confirm
              question={intl.formatMessage(
                { id: "organisation.leaveConfirm" },
                { name: isolate(shown.name) },
              )}
              confirmLabel={intl.formatMessage({ id: "organisation.leave" })}
              cancelLabel={intl.formatMessage({ id: "common.cancel" })}
              onConfirm={() => void end()}
              onCancel={cancel}
              busy={busy}
            />
          ) : (
            <PillButton
              ref={trigger}
              label={intl.formatMessage({ id: "organisation.leave" })}
              onPress={ask}
              disabled={busy}
            />
          )}
        </>
      }
    >
      {back}
      <PageHeader
        name={shown.name}
        identifier={intl.formatMessage(
          { id: "organisations.ownRole" },
          { role: roleName(shown.role, intl) },
        )}
        description={shown.description}
      />
      {!shown.verified && (
        <Text tone="muted">{intl.formatMessage({ id: "organisation.private" })}</Text>
      )}
      {failedRead}
      {manages(shown.role) && (
        <InvitationsPart
          api={api}
          organisation={shown}
          invitations={invitations}
          change={change}
          byline={byline}
        />
      )}
      <Section title={intl.formatMessage({ id: "organisation.members" })} start={membersStart}>
        <PagedEntries list={members} words={WORDS} testID="members">
          {(member) => (
            <MemberPanel
              key={member.id}
              byline={byline(member)}
              role={member.role}
              own={shown.role}
              self={member.account === api.account}
              change={change}
              setRole={(role) => setRole(member, role)}
              remove={() => remove(member)}
              organisation={shown.name}
            />
          )}
        </PagedEntries>
      </Section>
    </ActionScreen>
  );
}

/** Whether the hub answered that the organisation is none of this account's. */
function isGone(first: ListSnapshot<Organisation>["first"]): boolean {
  return (
    first.kind === "error" &&
    first.problem.kind === "organisation" &&
    first.problem.code === "not_found"
  );
}

/** Why nothing of the organisation shows any more. It takes focus: what had it is gone. */
function Ended({ text }: { text: string }) {
  const sentence = useRef<FocusTarget>(null);
  useEffect(() => focus(sentence.current), []);
  return (
    <View ref={sentence} tabIndex={-1} testID="organisation-ended">
      <Panel>
        <Text>{text}</Text>
      </Panel>
    </View>
  );
}
