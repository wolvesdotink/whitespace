import { useFocusEffect, useLocalSearchParams, useRouter } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { Platform } from "react-native";
import { SignInPasskey } from "../onboarding/SignInPasskey";
import { signInWithKeyFile, signInWithPasskey } from "../onboarding/signInWithPasskey";
import { useSignUp } from "../onboarding/useSignUp";
import { useFileQuestion, useIsAsked } from "../passkeys/useQuestion";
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
  const keyFile = actions.keyFile();
  const { choose, close } = useFileQuestion(keyFile);
  const use = () => {
    close();
    void signInWithPasskey(actions);
  };
  const [asked, setAsked] = useState(false);
  const wayBack = actions.wayBack();
  const hub = useSignUp(true);
  useFocusEffect(
    useCallback(() => {
      void wayBack?.list().then((own) => setAsked(own.ok && own.value.length > 0));
    }, [wayBack]),
  );
  if (state.status !== "none") return null;
  return (
    <SignInPasskey
      busy={state.busy}
      isAsked={isAsked}
      problem={state.passkey?.problem ?? null}
      asked={asked}
      comesBack={asked || hub === "unread" || hub?.email_addresses === true}
      {...(actions.hasPasskeys() && { onUse: use })}
      {...(keyFile && { onKeyFile: () => void signInWithKeyFile(actions, choose) })}
      onBack={leave}
    />
  );
}
