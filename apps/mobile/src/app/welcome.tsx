import { Onboarding } from "../onboarding/OnboardingScreens";
import { useSession } from "../session/SessionProvider";

/**
 * Onboarding, while this device holds no account that is signed in and set
 * up. One route shows the screen for the session's state, so a restart in
 * the middle comes back to the same step.
 */
export default function WelcomeScreen() {
  const { state, actions } = useSession();
  return <Onboarding state={state} actions={actions} />;
}
