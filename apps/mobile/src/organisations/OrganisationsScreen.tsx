import { IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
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
import type { ReceivedInvitation } from "./api";
import { roleName } from "./roles";
import { NEW_ORGANISATION_PATH, organisationHref } from "./routes";
import { Section } from "./Section";
import { type Change, ChangeNotice, useChange } from "./useChange";

type Invitation = ReceivedInvitation & { readonly inviter: Byline | null };

const WORDS = {
  loading: "organisations.loading",
  empty: "organisations.what",
  more: "organisations.more",
  loadingMore: "organisations.loadingMore",
} as const;
const INVITATION_WORDS = {
  loading: "organisations.loadingInvitations",
  empty: "organisations.noInvitations",
  more: "organisations.moreInvitations",
  loadingMore: "organisations.loadingInvitations",
} as const;

/**
 * The organisations the account is a member of, each with its role, and
 * above them the invitations it can accept or decline. Both are read when
 * the page opens. No number of either, for anyone.
 */
export function OrganisationsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const { organisations, announcer } = storesFor(api);
  const [invitations] = useState(
    () =>
      new PagedList<Invitation>(async (cursor) => {
        const answer = await api.readReceivedInvitations(cursor);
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
    void organisations.refresh();
    void invitations.refresh();
  }, [organisations, invitations]);
  useEffect(read, [read]);
  const change = useChange(read);
  const settled = (invitation: Invitation, said: "joined" | "declined") => {
    invitations.filter((item) => item.id !== invitation.id);
    if (said === "joined") void organisations.refresh();
    focus(start.current);
    announcer.say(`organisations.${said}`, { name: isolate(invitation.name) });
  };
  return (
    <ActionScreen
      testID="organisations"
      actions={
        <>
          <ChangeNotice change={change} />
          <PillButton
            label={intl.formatMessage({ id: "newOrganisation.title" })}
            {...linkTo(NEW_ORGANISATION_PATH)}
          />
        </>
      }
    >
      <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      <View ref={start} tabIndex={-1} testID="organisations-start">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "organisations.title" })}
        </Text>
      </View>
      {first.kind === "idle" || first.kind === "loading" ? (
        // Both parts show together, so an invitation that arrives later
        // moves nothing under a finger.
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: WORDS.loading })}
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
                    change={change}
                    accept={() =>
                      void change.run(
                        () => api.acceptInvitation(invitation.organisation, invitation.id),
                        () => settled(invitation, "joined"),
                      )
                    }
                    decline={() =>
                      void change.run(
                        () => api.endInvitation(invitation.organisation, invitation.id),
                        () => settled(invitation, "declined"),
                      )
                    }
                  />
                )}
              </PagedEntries>
            </Section>
          )}
          <Section title={intl.formatMessage({ id: "organisations.memberships" })}>
            <PagedEntries list={organisations} words={WORDS} testID="organisations">
              {({ id, name, role }) => {
                const own = intl.formatMessage(
                  { id: "organisations.ownRole" },
                  { role: roleName(role, intl) },
                );
                return (
                  <Panel key={id}>
                    <BylineView
                      byline={{
                        name,
                        handle: own,
                        open: {
                          label: intl.formatMessage(
                            { id: "organisations.open" },
                            { name: isolate(name), role: own },
                          ),
                          ...linkTo(organisationHref(id)),
                        },
                      }}
                    />
                  </Panel>
                );
              }}
            </PagedEntries>
          </Section>
        </>
      )}
    </ActionScreen>
  );
}

function InvitationPanel({
  invitation: { name, role, inviter, invitedBy },
  change: { busy, failed },
  accept,
  decline,
}: {
  invitation: Invitation;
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
        {intl.formatMessage({ id: "organisations.invitedAs" }, { role: roleName(role, intl) })}
      </Text>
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
