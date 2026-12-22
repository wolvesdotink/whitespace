import { useRouter } from "expo-router";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { useSession } from "../session/SessionProvider";

/**
 * The recovery phrase after onboarding, for a person who put it off. The
 * page is open only while this device still has the phrase, so it closes
 * by itself once the person kept it.
 */
export default function RecoveryPhraseScreen() {
  const { state, actions } = useSession();
  const router = useRouter();
  if (state.status !== "signed_in") return null;
  return (
    <KeepPhrase
      key={state.record}
      read={() => actions.readPhrase()}
      storageKept={state.storageKept}
      onKept={() => actions.forgetPhrase()}
      onLater={() => (router.canGoBack() ? router.back() : router.replace("/account"))}
      askLater={false}
    />
  );
}
