import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useConfirmation } from "../onboarding/Confirm";
import type { FoundOrganisation } from "../organisations/api";
import { PickOrganisation } from "../organisations/PickOrganisation";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { nameOf } from "../people/PeopleList";
import { profileByHandle } from "../people/resolvePage";
import type { AccountApi, Outcome } from "../session/controller";
import type { PageKind } from "../session/problems";
import { type Byline, storesFor } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import type { PagesApi, SentInvitation } from "./api";
import { VOICES_OFFERED } from "./offered";
import type { RoleWords } from "./roles";
import { Section } from "./Section";
import { type Change, HANDLE_REFUSALS, useEntered, useRefusedField } from "./useChange";

/** An invited account, or a member under its account id, with what names it. */
export type Named<R extends string> = SentInvitation<R> & { readonly byline: Byline };

/** What a list of invitations says, sent or received. */
export const INVITATION_WORDS = {
  loading: "organisations.loadingInvitations",
  empty: "organisations.noInvitations",
  rule: "organisations.invitationRule",
  more: "organisations.moreInvitations",
  loadingMore: "organisations.loadingInvitations",
} as const;

/** What who may invite sees of the open invitations: the way to send one, and to withdraw each. */
export function InvitationsPart<R extends string>({
  api,
  requests,
  kind,
  id,
  offered,
  note,
  words,
  invitations,
  change,
  byline,
}: {
  api: AccountApi;
  requests: PagesApi<R, unknown, unknown>;
  kind: PageKind;
  /** What the invitations are to. */
  id: string;
  /** The roles the person may invite with, lowest first. */
  offered: readonly R[];
  /** What an invitation tells of whoever sends it, if anything. */
  note: MessageId | null;
  words: RoleWords<R>;
  invitations: PagedList<Named<R>>;
  change: Change;
  byline: (named: Named<R>) => TimelineByline;
}) {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  // The form takes the place of its button, as a question does.
  const { confirming: inviting, ask, cancel, trigger } = useConfirmation();
  /** Invites the person with a handle, or an organisation. */
  const invite = (whom: string | FoundOrganisation, role: R) =>
    change.run(
      async (): Promise<Outcome<string>> => {
        if (typeof whom !== "string") {
          const sent = await requests.invite(id, whom.id, role);
          return sent.ok ? { ok: true, value: whom.name } : sent;
        }
        const found = await profileByHandle(api, whom, kind);
        if (!found.ok) return found;
        const profile = found.value;
        const sent = await requests.invite(id, profile.account, role);
        return sent.ok ? { ok: true, value: nameOf({ kind: "profile", profile }, intl) } : sent;
      },
      (name) => {
        void invitations.refresh();
        cancel();
        announcer.say("organisation.invited", { name: isolate(name) });
      },
    );
  const withdraw = (invitation: Named<R>, name: string) =>
    change.run(
      () => requests.endInvitation(id, invitation.id),
      () => {
        invitations.filter((item) => item.id !== invitation.id);
        focus(start.current);
        announcer.say("organisation.withdrawn", { name: isolate(name) });
      },
    );
  return (
    <Section title={intl.formatMessage({ id: "organisations.invitations" })} start={start}>
      {inviting ? (
        <InviteForm
          api={api}
          organisations={kind === "project" && VOICES_OFFERED}
          offered={offered}
          note={note}
          words={words}
          change={change}
          send={(whom, role) => void invite(whom, role)}
          cancel={() => {
            change.clear();
            cancel();
          }}
        />
      ) : (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "organisation.invite" })}
            onPress={ask}
            disabled={change.busy}
          />
        </View>
      )}
      <PagedEntries list={invitations} words={INVITATION_WORDS} testID="sent-invitations">
        {(invitation) => {
          const line = byline(invitation);
          return (
            <Panel key={invitation.id} testID="sent-invitation">
              <BylineView byline={line} />
              <Text>
                {intl.formatMessage(
                  { id: "organisations.invitedAs" },
                  { role: words.name(invitation.role, intl) },
                )}
              </Text>
              {invitation.byline.kind === "organisation" && (
                <Text>{intl.formatMessage({ id: "projects.invite.answers" })}</Text>
              )}
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  label={intl.formatMessage({ id: NAMED_LABELS.withdrawInvitation.label })}
                  name={intl.formatMessage(
                    { id: NAMED_LABELS.withdrawInvitation.name },
                    { name: isolate(line.name) },
                  )}
                  onPress={() => void withdraw(invitation, line.name)}
                  disabled={change.busy}
                />
              </View>
            </Panel>
          );
        }}
      </PagedEntries>
    </Section>
  );
}

/** Whom an invitation can go to, each with the label of its button. */
const WHOM = [
  ["person", "projects.invite.person"],
  ["organisation", "projects.invite.organisation"],
] as const;

function InviteForm<R extends string>({
  api,
  organisations,
  offered,
  note,
  words,
  change,
  send,
  cancel,
}: {
  api: AccountApi;
  /** Whether an organisation can be invited too. */
  organisations: boolean;
  offered: readonly R[];
  note: MessageId | null;
  words: RoleWords<R>;
  change: Change;
  send: (whom: string | FoundOrganisation, role: R) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [handle, setHandle] = useEntered(change, "");
  const [chosen, setChosen] = useEntered(change, offered[0]);
  const [kind, setKind] = useState<(typeof WHOM)[number][0]>("person");
  const [organisation, setOrganisation] = useEntered<FoundOrganisation | null>(change, null);
  const { ref, ...field } = useRefusedField(change, HANDLE_REFUSALS);
  const first = useRef<FocusTarget>(null);
  useEffect(() => focus(first.current ?? ref.current), [ref]);
  const whom = kind === "person" ? handle : organisation;
  // What the own role may offer can shrink while the form is open.
  const role = offered.find((option) => option === chosen) ?? offered.at(-1);
  const { busy } = change;
  if (role === undefined) return null;
  return (
    <Panel gap="lg" testID="invite-form">
      {organisations && (
        <Choices testID="invite-whom" question={intl.formatMessage({ id: "projects.invite.whom" })}>
          {WHOM.map(([option, label], at) => (
            <PillButton
              key={option}
              ref={at === 0 ? first : null}
              variant={option === kind ? "primary" : "outline"}
              active={option === kind}
              label={intl.formatMessage({ id: label })}
              onPress={() => {
                setKind(option);
                setOrganisation(null);
              }}
              disabled={busy}
            />
          ))}
        </Choices>
      )}
      {kind === "organisation" ? (
        <PickOrganisation
          api={api}
          change={change}
          chosen={organisation}
          choose={setOrganisation}
        />
      ) : (
        <TextField
          {...field}
          ref={ref}
          testID="invite-handle"
          label={intl.formatMessage({ id: "organisation.inviteHandle" })}
          hint={intl.formatMessage({ id: "organisation.inviteHint" })}
          value={handle}
          onChangeText={setHandle}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          autoComplete="off"
          disabled={busy}
        />
      )}
      <Choices
        testID="invite-role"
        question={intl.formatMessage({ id: "organisation.inviteRole" })}
        description={[words.means(role, intl)]}
      >
        {offered.map((option) => (
          <PillButton
            key={option}
            variant={option === role ? "primary" : "outline"}
            active={option === role}
            label={words.name(option, intl)}
            onPress={() => setChosen(option)}
            disabled={busy}
          />
        ))}
      </Choices>
      {note !== null && <Text>{intl.formatMessage({ id: note })}</Text>}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          label={intl.formatMessage({ id: "common.cancel" })}
          onPress={cancel}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: "organisation.sendInvitation" })}
          onPress={() => whom !== null && send(whom, role)}
          disabled={busy || whom === null}
        />
      </View>
    </Panel>
  );
}
