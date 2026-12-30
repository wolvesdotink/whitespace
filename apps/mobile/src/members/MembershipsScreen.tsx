import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import type { Href } from "expo-router";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import type { Entry, MembershipsApi, ReceivedInvitation } from "./api";
import { INVITATION_WORDS } from "./InvitationsPart";
import type { RoleWords } from "./roles";
import { Section } from "./Section";
import { type Change, ChangeNotice, useChange } from "./useChange";

/** Who the page is about: the person, or an organisation they act for. */
const OWN = {
  memberships: "organisations.memberships",
  joined: "organisations.joined",
  declined: "organisations.declined",
  invitedPublic: "projects.invitedPublic",
  invitedWithPart: "projects.invitedWithPart",
} as const satisfies Subject;
export type Subject = Readonly<
  Record<"memberships" | "joined" | "declined" | "invitedPublic" | "invitedWithPart", MessageId>
>;

/** How an entry is left in the list, for one that has no page to do it on. */
export type Leaving<E> = {
  /** What leaving means, with the entry's name, or null where it is not possible. */
  readonly question: (entry: E) => MessageId | null;
  /** Why it is not possible. */
  readonly stays: MessageId;
  readonly left: MessageId;
  readonly button: { readonly label: MessageId; readonly name: MessageId };
};

type Invitation<R extends string> = ReceivedInvitation<R> & { readonly inviter: Byline | null };

/**
 * What the account, or an organisation, is a member of, each with its role, and above it the
 * invitations it can accept or decline. Both are read when the page opens.
 * No number of either, for anyone.
 */
export function MembershipsScreen<R extends string, E extends Entry<R>>({
  api,
  requests,
  list,
  testID,
  words,
  roles,
  standing,
  about = OWN,
  invitedFor = null,
  back = "/account",
  hrefOf,
  leaving,
  onLeft,
  more,
  createHref,
  children,
}: {
  api: AccountApi;
  requests: MembershipsApi<R, E>;
  /** The list, read when the page opens. `storesFor` owns the account's. */
  list: PagedList<E>;
  testID: string;
  /** `open` takes the name and the standing. */
  words: EntriesWords &
    Readonly<Record<"title", MessageId>> & {
      readonly open?: MessageId;
      readonly create?: MessageId;
      /** What accepting an invitation makes public. */
      readonly joining?: MessageId;
    };
  roles: RoleWords<R>;
  /** The line under an entry's name: the role in it, and what else matters. */
  standing: (entry: E) => string;
  about?: Subject;
  /** Whom an invitation is for and who can answer it, unless that is the person alone. */
  invitedFor?: string | null;
  back?: Href & string;
  /** The page of an entry, unless the person has none to open. */
  hrefOf?: (id: string) => Href;
  leaving?: Leaving<E>;
  /** Takes an entry that was left off `list`, and off every other list that holds it. */
  onLeft?: (entry: E) => void;
  /** What else stands with an entry. */
  more?: (entry: E) => React.ReactNode;
  createHref?: Href;
  /** What stands below the list. */
  children?: ReactNode;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(back);
  const { announcer } = storesFor(api);
  const [invitations] = useState(
    () =>
      new PagedList<Invitation<R>>(async (cursor) => {
        const answer = await requests.readReceivedInvitations(cursor);
        if (!answer.ok) return answer;
        const { items, nextCursor } = answer.value;
        const inviters = items.flatMap(({ invitedBy }) => (invitedBy === null ? [] : [invitedBy]));
        const bylines = await bylinesOf(api, inviters);
        const named = items.map((item) => ({
          ...item,
          inviter:
            item.invitedBy === null
              ? null
              : (bylines.get(item.invitedBy) ?? { kind: "unknown" as const }),
        }));
        return { ok: true, value: { items: named, nextCursor } };
      }),
  );
  const { first, items } = useSnapshot(invitations);
  const start = useRef<FocusTarget>(null);
  const read = useCallback(() => {
    void list.refresh();
    void invitations.refresh();
  }, [list, invitations]);
  useEffect(read, [read]);
  const change = useChange(read);
  const settled = (invitation: Invitation<R>, said: "joined" | "declined") => {
    invitations.filter((item) => item.id !== invitation.id);
    if (said === "joined") void list.refresh();
    focus(start.current);
    announcer.say(about[said], { name: isolate(invitation.name) });
  };
  const left = (entry: E, words: Leaving<E>) => {
    onLeft?.(entry);
    focus(start.current);
    announcer.say(words.left, { name: isolate(entry.name) });
  };
  return (
    <ActionScreen
      testID={testID}
      back={leave}
      actions={
        <>
          <ChangeNotice change={change} />
          {words.create !== undefined && createHref !== undefined && (
            <PillButton label={intl.formatMessage({ id: words.create })} {...linkTo(createHref)} />
          )}
        </>
      }
    >
      <View ref={start} tabIndex={-1} testID={`${testID}-start`}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: words.title })}
        </Text>
      </View>
      {first.kind === "idle" || first.kind === "loading" ? (
        // Both parts show together, so an invitation that arrives later
        // moves nothing under a finger.
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loading })}
        </Text>
      ) : (
        <>
          {(first.kind === "error" || items.length > 0) && (
            <Section title={intl.formatMessage({ id: "organisations.invitations" })}>
              <PagedEntries list={invitations} words={INVITATION_WORDS} testID="invitations">
                {(invitation) => (
                  <InvitationPanel
                    key={invitation.id}
                    invitation={invitation}
                    words={roles}
                    joining={words.joining}
                    about={about}
                    invitedFor={invitedFor}
                    change={change}
                    accept={() =>
                      void change.run(
                        () => requests.acceptInvitation(invitation.to, invitation.id),
                        () => settled(invitation, "joined"),
                      )
                    }
                    decline={() =>
                      void change.run(
                        () => requests.endInvitation(invitation.to, invitation.id),
                        () => settled(invitation, "declined"),
                      )
                    }
                  />
                )}
              </PagedEntries>
            </Section>
          )}
          <Section title={intl.formatMessage({ id: about.memberships })}>
            <PagedEntries list={list} words={words} testID={testID}>
              {(entry) => {
                const line = standing(entry);
                return (
                  <Panel key={entry.id}>
                    <BylineView
                      byline={{
                        // The space keeps the name's last word apart from
                        // the line below it, where both are read as one text.
                        name: `${entry.name} `,
                        handle: line,
                        ...(words.open !== undefined &&
                          hrefOf !== undefined && {
                            open: {
                              label: intl.formatMessage(
                                { id: words.open },
                                { name: isolate(entry.name), role: line },
                              ),
                              ...linkTo(hrefOf(entry.id)),
                            },
                          }),
                      }}
                    />
                    {more?.(entry)}
                    {leaving !== undefined && (
                      <LeavePart
                        entry={entry}
                        leaving={leaving}
                        change={change}
                        leave={() =>
                          void change.run(
                            () => requests.leave(entry.id),
                            () => left(entry, leaving),
                          )
                        }
                      />
                    )}
                  </Panel>
                );
              }}
            </PagedEntries>
          </Section>
          {children}
        </>
      )}
    </ActionScreen>
  );
}

/** The way out of one entry, after a question, or why there is none. */
export function LeavePart<E extends Entry<string>>({
  entry,
  leaving,
  change: { busy, failed },
  leave,
}: {
  entry: E;
  leaving: Leaving<E>;
  change: Change;
  leave: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation(failed);
  const question = leaving.question(entry);
  if (question === null) return <Text>{intl.formatMessage({ id: leaving.stays })}</Text>;
  const values = { name: isolate(entry.name) };
  return confirming ? (
    <Confirm
      question={intl.formatMessage({ id: question }, values)}
      confirmLabel={intl.formatMessage({ id: leaving.button.label })}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={leave}
      onCancel={cancel}
      busy={busy}
    />
  ) : (
    <View style={{ flexDirection: "row" }}>
      <PillButton
        ref={trigger}
        label={intl.formatMessage({ id: leaving.button.label })}
        name={intl.formatMessage({ id: leaving.button.name }, values)}
        onPress={ask}
        disabled={busy}
      />
    </View>
  );
}

function InvitationPanel<R extends string>({
  invitation: { name, role, inviter, invitedBy, publicAt, publicWithPart },
  words,
  joining,
  about,
  invitedFor,
  change: { busy, failed },
  accept,
  decline,
}: {
  invitation: Invitation<R>;
  words: RoleWords<R>;
  joining: MessageId | undefined;
  about: Subject;
  invitedFor: string | null;
  change: Change;
  accept: () => void;
  decline: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { confirming, ask, cancel, trigger } = useConfirmation(failed);
  const values = { name: isolate(name) };
  return (
    <Panel testID="invitation">
      <Text variant="label" level={3}>
        {name}
      </Text>
      <Text>
        {intl.formatMessage({ id: "organisations.invitedAs" }, { role: words.name(role, intl) })}
      </Text>
      <Text>{words.means(role, intl)}</Text>
      {invitedFor !== null && <Text>{invitedFor}</Text>}
      {joining !== undefined && <Text>{intl.formatMessage({ id: joining })}</Text>}
      {publicAt && (
        <Text>
          {intl.formatMessage({ id: about.invitedPublic }, { date: new Date(publicAt * 1000) })}
        </Text>
      )}
      {publicWithPart && <Text>{intl.formatMessage({ id: about.invitedWithPart })}</Text>}
      {inviter === null ? (
        <Text tone="muted">{intl.formatMessage({ id: "organisations.inviterDeleted" })}</Text>
      ) : (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "organisations.invitedBy" })}
          </Text>
          <BylineView
            byline={bylineOf(inviter, intl, (handle) =>
              linkTo(pageHref(handle, invitedBy ?? undefined)),
            )}
          />
        </View>
      )}
      {confirming ? (
        <Confirm
          question={intl.formatMessage({ id: "organisations.declineConfirm" }, values)}
          confirmLabel={intl.formatMessage({ id: "organisations.decline" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={decline}
          onCancel={cancel}
          busy={busy}
        />
      ) : (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: NAMED_LABELS.declineInvitation.label })}
            name={intl.formatMessage({ id: NAMED_LABELS.declineInvitation.name }, values)}
            onPress={ask}
            disabled={busy}
          />
          <PillButton
            label={intl.formatMessage({ id: NAMED_LABELS.acceptInvitation.label })}
            name={intl.formatMessage({ id: NAMED_LABELS.acceptInvitation.name }, values)}
            onPress={accept}
            disabled={busy}
          />
        </View>
      )}
    </Panel>
  );
}
