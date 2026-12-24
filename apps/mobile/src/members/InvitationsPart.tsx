import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useConfirmation } from "../onboarding/Confirm";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { nameOf } from "../people/PeopleList";
import { handleOf } from "../people/resolvePage";
import { checkHandle } from "../profile/rules";
import type { AccountApi, Outcome } from "../session/controller";
import type { PageKind } from "../session/problems";
import { type Byline, storesFor } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import type { PagesApi, SentInvitation } from "./api";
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
  const invite = (typed: string, role: R) =>
    change.run(
      async (): Promise<Outcome<string>> => {
        const handle = handleOf(typed);
        const found =
          checkHandle(handle) === null
            ? await api.readProfileByHandle(handle)
            : ({ ok: true, value: null } as const);
        if (!found.ok) return found;
        const profile = found.value;
        if (profile === null) {
          return { ok: false, problem: { kind, code: "unknown_handle" } };
        }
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
          offered={offered}
          note={note}
          words={words}
          change={change}
          send={(handle, role) => void invite(handle, role)}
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

function InviteForm<R extends string>({
  offered,
  note,
  words,
  change,
  send,
  cancel,
}: {
  offered: readonly R[];
  note: MessageId | null;
  words: RoleWords<R>;
  change: Change;
  send: (handle: string, role: R) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [handle, setHandle] = useEntered(change, "");
  const [chosen, setChosen] = useEntered(change, offered[0]);
  const { ref, ...field } = useRefusedField(change, HANDLE_REFUSALS);
  useEffect(() => focus(ref.current), [ref]);
  // What the own role may offer can shrink while the form is open.
  const role = offered.find((option) => option === chosen) ?? offered.at(-1);
  const { busy } = change;
  if (role === undefined) return null;
  return (
    <Panel gap="lg" testID="invite-form">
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
          onPress={() => send(handle, role)}
          disabled={busy}
        />
      </View>
    </Panel>
  );
}
