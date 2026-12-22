import { useRouter } from "expo-router";
import { SignIn } from "../onboarding/SignIn";
import { useSession } from "../session/SessionProvider";

/** Open only while this device holds no account, so it closes by itself once one is signed in. */
export default function SignInScreen() {
  const { actions } = useSession();
  const router = useRouter();
  return (
    <SignIn
      onSignIn={(handle, phrase) => actions.signIn(handle, phrase)}
      onBack={() => (router.canGoBack() ? router.back() : router.replace("/welcome"))}
    />
  );
}
