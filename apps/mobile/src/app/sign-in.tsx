import { Redirect } from "expo-router";
import { SignInPasskey } from "../onboarding/SignInPasskey";
import { signInWithPasskey } from "../onboarding/signInWithPasskey";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/** Open only while this device holds no account, so it closes by itself once one is signed in. */
export default function SignInScreen() {
  const { state, actions } = useSession();
  const leave = useLeave("/welcome");
  if (state.status !== "none") return null;
  if (!actions.hasPasskeys()) return <Redirect href="/sign-in-with-phrase" />;
  return (
    <SignInPasskey
      busy={state.busy}
      problem={state.passkey?.problem ?? null}
      onUse={() => void signInWithPasskey(actions)}
      onBack={leave}
    />
  );
}
