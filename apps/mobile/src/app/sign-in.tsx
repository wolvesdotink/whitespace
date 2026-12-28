import { Redirect, useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import { useCallback, useEffect } from "react";
import { Platform } from "react-native";
import { SignInPasskey } from "../onboarding/SignInPasskey";
import { signInWithPasskey } from "../onboarding/signInWithPasskey";
import { useIsAsked } from "../passkeys/useQuestion";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/**
 * Open only while this device holds no account, so it closes by itself once
 * one is signed in. `pressed` says that the button of the page before asked
 * for the passkey, on a phone. In a browser the sheet opened in that press.
 */
export default function SignInScreen() {
  const { state, actions } = useSession();
  const leave = useLeave("/welcome");
  useFocusEffect(useCallback(() => () => actions.leavePasskey(), [actions]));
  const router = useRouter();
  const { pressed } = useLocalSearchParams<{ pressed?: string }>();
  const asks = Platform.OS !== "web" && pressed !== undefined;
  useEffect(() => {
    if (!asks) return;
    router.setParams({ pressed: undefined });
    if (actions.hasPasskeys()) void signInWithPasskey(actions);
  }, [asks, actions, router]);
  const isAsked = useIsAsked(actions.passkeyQuestion());
  if (state.status !== "none") return null;
  if (!actions.hasPasskeys()) return <Redirect href="/sign-in-with-phrase" />;
  return (
    <SignInPasskey
      busy={state.busy}
      isAsked={isAsked}
      problem={state.passkey?.problem ?? null}
      onUse={() => void signInWithPasskey(actions)}
      onBack={leave}
    />
  );
}
