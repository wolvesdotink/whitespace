import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { SessionState } from "../session/controller";
import { needsOnboarding, useSession } from "../session/SessionProvider";
import { storesFor, useSnapshot } from "../state/accountStores";

/**
 * The account: the way to its export and its deletion, and this device's
 * sign-in. Signing out follows the identity protocol: the hub records the
 * sign-out, then the device deletes its key. The account's root key stays
 * in this browser.
 */
export default function AccountScreen() {
  const { state, actions } = useSession();
  if (state.status !== "signed_in") return null;
  const signOut = async () => {
    const { draft } = storesFor(state.api);
    // The composer's pending post is given up first, while the hub still
    // accepts this device's deletions.
    await actions.signOut(async () => {
      const gate = await draft.beforeSignOut();
      return gate.ok ? null : gate.problem;
    });
    if (actions.getState().status === "signed_in") draft.signOutFailed();
  };
  return <SignedInDevice state={state} signOut={() => void signOut()} />;
}

function SignedInDevice({
  state,
  signOut,
}: {
  state: Extract<SessionState, { status: "signed_in" }>;
  signOut: () => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  // A post the composer began to publish. Signing out gives it up at the
  // hub first, so the question says so, and closes if that changes while
  // it is open.
  const atStake = useSnapshot(storesFor(state.api).draft).pending !== "none";
  const { confirming, ask, cancel, trigger } = useConfirmation(atStake);
  const running = state.busy;
  const busy = running !== null;
  return (
    <ActionScreen
      testID="account"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({
              id: atStake ? "account.confirmUnsent" : "account.confirm",
            })}
            confirmLabel={intl.formatMessage({ id: "account.signOut" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => {
              cancel();
              signOut();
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
            onPress={ask}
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
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.deviceTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.body" })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: "account.rootKeyStays" })}</Text>
        {state.problem !== null && <ProblemNotice problem={state.problem} />}
      </Panel>
    </ActionScreen>
  );
}
