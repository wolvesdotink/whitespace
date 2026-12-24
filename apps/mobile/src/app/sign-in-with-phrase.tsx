import { MESSAGES_OFFERED } from "../messages/offered";
import { SignIn } from "../onboarding/SignIn";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";
import { storesFor } from "../state/accountStores";

/**
 * Open only while this device holds no account, so it closes by itself once
 * one is signed in. The words then bring the messages back from a backup.
 */
export default function SignInScreen() {
  const { actions } = useSession();
  const leave = useLeave("/welcome");
  const signIn = async (phrase: string) => {
    const problem = await actions.signIn(phrase);
    const state = actions.getState();
    if (MESSAGES_OFFERED && problem === null && state.status === "signed_in") {
      void storesFor(state.api).conversations.backup.restore(phrase);
    }
    return problem;
  };
  return <SignIn onSignIn={signIn} onBack={leave} />;
}
