import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { needsOnboarding, useSession } from "../session/SessionProvider";

/**
 * This device and its sign-in. Signing out follows the identity protocol:
 * the hub records the sign-out, then the device deletes its key. The
 * account's root key stays in this browser.
 */
export default function AccountScreen() {
  const intl = useIntl();
  const router = useRouter();
  const { state, actions } = useSession();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  if (state.status !== "signed_in") return null;
  const busy = state.busy;
  return (
    <ActionScreen
      testID="account"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({ id: "account.confirm" })}
            confirmLabel={intl.formatMessage({ id: "account.signOut" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => {
              cancel();
              void actions.signOut();
            }}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <PillButton
            ref={trigger}
            variant="primary"
            label={intl.formatMessage({ id: busy ? "account.signingOut" : "account.signOut" })}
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
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "account.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.body" })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: "account.rootKeyStays" })}</Text>
        {state.problem !== null && <ProblemNotice problem={state.problem} />}
      </Panel>
    </ActionScreen>
  );
}
