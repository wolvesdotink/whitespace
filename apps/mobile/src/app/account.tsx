import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useFocusEffect, useRouter } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform } from "react-native";
import { ReadersPanel } from "../account/Readers";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { COSTS_PATH } from "../costs/routes";
import { DEVICES_PATH } from "../devices/devices";
import { isolate } from "../i18n/isolate";
import { LegalLinks } from "../legal/LegalLinks";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { ORGANISATIONS_PATH } from "../organisations/routes";
import { PROJECTS_PATH } from "../projects/routes";
import { PushControl } from "../push/PushControl";
import type { SessionState } from "../session/controller";
import { needsOnboarding, useSession } from "../session/SessionProvider";
import { storesFor, useSnapshot } from "../state/accountStores";

/** What a person can be a member of, each with the way there. */
const MEMBERSHIPS = [
  {
    title: "organisations.title",
    what: "organisations.what",
    link: "organisations.link",
    path: ORGANISATIONS_PATH,
  },
  {
    title: "projects.title",
    what: "projects.what",
    link: "projects.link",
    path: PROJECTS_PATH,
  },
] as const;

/**
 * The account: the way to its export and its deletion, and this device's
 * sign-in. Signing out follows the identity protocol: the hub records the
 * sign-out, then the device deletes its key.
 */
export default function AccountScreen() {
  const { state, actions } = useSession();
  if (state.status !== "signed_in") return null;
  const signOut = async (withdraw: boolean) => {
    const { draft } = storesFor(state.api);
    // The composer's pending post is given up first, while the hub still
    // accepts this device's deletions, unless the person chose to sign out
    // anyway while a copy of it may still arrive.
    await actions.signOut(async () => {
      const gate = await draft.beforeSignOut(withdraw);
      return gate.ok ? null : gate.problem;
    });
    if (actions.getState().status === "signed_in") draft.signOutFailed();
  };
  return (
    <SignedInDevice
      key={state.record}
      state={state}
      signOut={(withdraw) => void signOut(withdraw)}
    />
  );
}

function SignedInDevice({
  state,
  signOut,
}: {
  state: Extract<SessionState, { status: "signed_in" }>;
  /** Signs out, after giving the composer's pending post up when `withdraw`. */
  signOut: (withdraw: boolean) => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  // A post the composer began to publish. Signing out gives it up at the
  // hub first, so the question says so, and closes if that changes while
  // it is open.
  const atStake = useSnapshot(storesFor(state.api).draft).pending !== "none";
  // One question to the hub each time this page comes to the front, and at
  // no other time: no timer, no other screen (app README, "Decisions").
  const mark = storesFor(state.api).newNotifications;
  const fresh = useSnapshot(mark);
  useFocusEffect(
    useCallback(() => {
      void mark.check();
    }, [mark]),
  );
  // Only a handle Whitespace shows lets the person sign in again, so each
  // question reads the profile, and the action waits for the answer.
  const [answer, setAnswer] = useState<Awaited<ReturnType<typeof state.api.readProfile>> | null>(
    null,
  );
  // The answer to an earlier question must not stand under this one.
  const reading = useRef(0);
  const profile = answer?.ok === true ? answer.value : null;
  const handle = (profile?.removed_by_case ?? null) === null ? profile?.handle : undefined;
  const again: MessageId =
    answer === null
      ? "account.confirmReading"
      : !answer.ok
        ? "account.confirmUnread"
        : handle === undefined
          ? "account.confirmNoHandle"
          : "account.confirm";
  const asks: MessageId[] = state.phraseDue ? ["account.confirmDue"] : [];
  if (atStake) asks.push("account.confirmUnsent");
  const { confirming, ask, cancel, trigger } = useConfirmation(asks.join());
  const running = state.busy;
  const busy = running !== null;
  return (
    <ActionScreen
      testID="account"
      actions={
        confirming ? (
          <Confirm
            question={[again, ...asks]
              .map((id) => intl.formatMessage({ id }, { handle: isolate(`@${handle}`) }))
              .join(" ")}
            gate={{ field: null, ready: answer !== null }}
            confirmLabel={intl.formatMessage({ id: "account.signOut" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => {
              cancel();
              signOut(true);
            }}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <PillButton
            ref={trigger}
            variant="primary"
            label={intl.formatMessage({
              id:
                running === "delete"
                  ? "account.deleting"
                  : running === "sign_out"
                    ? "account.signingOut"
                    : "account.signOut",
            })}
            onPress={() => {
              setAnswer(null);
              ask();
              reading.current += 1;
              const read = reading.current;
              const show = (result: typeof answer) => {
                if (read === reading.current) setAnswer(result);
              };
              const unread = () => show({ ok: false, problem: { kind: "unexpected" } });
              state.api.readProfile().then(show, unread);
            }}
            disabled={busy}
          />
        )
      }
    >
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={() =>
          router.canGoBack()
            ? router.back()
            : router.replace(needsOnboarding(state) ? "/welcome" : "/profile")
        }
      />
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "account.title" })}
      </Text>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.dataTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.dataBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "account.export" })}
          onPress={() => router.push("/export-data")}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: "account.delete" })}
          onPress={() => router.push("/delete-account")}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: "footprint.link" })}
          onPress={() => router.push("/footprint")}
          disabled={busy}
        />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "recovery.title" })}
        </Text>
        <Text>
          {intl.formatMessage({ id: state.phraseDue ? "account.phraseDue" : "account.phraseKept" })}
        </Text>
        {state.phraseDue && (
          <PillButton
            label={intl.formatMessage({ id: "account.phraseWrite" })}
            {...linkTo("/recovery-phrase")}
            disabled={busy}
          />
        )}
      </Panel>
      {!needsOnboarding(state) && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "push.heading" })}
          </Text>
          {/* No phone takes a push yet, so there is nothing to say of it. */}
          {Platform.OS === "web" && <PushControl push={storesFor(state.api).push} />}
          <PillButton
            label={intl.formatMessage({ id: "devices.title" })}
            {...linkTo(DEVICES_PATH)}
            disabled={busy}
          />
        </Panel>
      )}
      <ReadersPanel disabled={busy} />
      {!needsOnboarding(state) &&
        MEMBERSHIPS.map(({ title, what, link, path }) => (
          <Panel key={path} gap="lg">
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: title })}
            </Text>
            <Text>{intl.formatMessage({ id: what })}</Text>
            <PillButton
              label={intl.formatMessage({ id: link })}
              {...linkTo(path)}
              disabled={busy}
            />
          </Panel>
        ))}
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "statements.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "notifications.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: fresh ? "notifications.linkNew" : "notifications.link" })}
          {...linkTo("/inbox")}
          disabled={busy}
        />
        <Text>{intl.formatMessage({ id: "statements.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "statements.link" })}
          onPress={() => router.push("/decisions")}
          disabled={busy}
        />
        <Text>{intl.formatMessage({ id: "reports.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "reports.link" })}
          onPress={() => router.push("/reports")}
          disabled={busy}
        />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.deviceTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.body" })}</Text>
        {state.problem !== null && <ProblemNotice problem={state.problem} />}
        {state.problem?.kind === "post_settling" && (
          // The sign-out stopped because a copy of the pending post may
          // still arrive. Waiting is the default; a person is never kept
          // signed in against their will (app README, "Decisions").
          <>
            <Text>{intl.formatMessage({ id: "account.signOutAnywayBody" })}</Text>
            <PillButton
              label={intl.formatMessage({ id: "account.signOutAnyway" })}
              onPress={() => signOut(false)}
              disabled={busy}
            />
          </>
        )}
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "costs.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "costs.accountBody" })}</Text>
        <PillButton label={intl.formatMessage({ id: "costs.link" })} {...linkTo(COSTS_PATH)} />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "legal.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "legal.accountBody" })}</Text>
        <LegalLinks />
      </Panel>
    </ActionScreen>
  );
}
