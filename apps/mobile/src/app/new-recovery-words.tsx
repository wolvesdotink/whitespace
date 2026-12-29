import { useLocalSearchParams } from "expo-router";
import { ReplaceWords } from "../devices/ReplaceWords";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** Makes a new key for the account. A paused device shows the same steps in place of the app. */
export default function NewRecoveryWordsScreen() {
  const api = useAccountApi();
  const leave = useLeave();
  const { without } = useLocalSearchParams<{ without?: string }>();
  if (api === null) return null;
  return (
    <ReplaceWords key={api.account} api={api} leave={leave} without={without?.split(",") ?? []} />
  );
}
