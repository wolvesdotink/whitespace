import { SignIn } from "../onboarding/SignIn";
import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";

/** Open only while this device holds no account, so it closes by itself once one is signed in. */
export default function SignInScreen() {
  const { actions } = useSession();
  const leave = useLeave("/welcome");
  return <SignIn onSignIn={(phrase) => actions.signIn(phrase)} onBack={leave} />;
}
