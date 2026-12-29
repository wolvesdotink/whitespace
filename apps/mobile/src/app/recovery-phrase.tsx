import { KeepAccount } from "../onboarding/KeepAccount";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/**
 * A passkey or the recovery phrase after onboarding, for a person who put both
 * off. The page is open only while this device holds the root key, so it closes
 * by itself once it does not.
 */
export default function RecoveryPhraseScreen() {
  const { state, actions } = useSession();
  const leave = useLeave("/account");
  if (state.status !== "signed_in") return null;
  return (
    <KeepAccount
      key={state.record}
      actions={actions}
      storageKept={state.storageKept}
      askLater={false}
      onLater={leave}
      onDone={leave}
    />
  );
}
