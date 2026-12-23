import { ReplaceWords } from "../devices/ReplaceWords";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** Replaces the 24 words. A paused device shows the same steps in place of the app. */
export default function NewRecoveryWordsScreen() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return null;
  return <ReplaceWords key={api.account} api={api} leave={leave} />;
}
