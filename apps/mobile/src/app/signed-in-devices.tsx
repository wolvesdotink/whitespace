import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../components/AccountNeeded";
import { DevicesScreen } from "../devices/DevicesScreen";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The account's devices. A notification opens it by its address, before the session is read. */
export default function DevicesRoute() {
  const api = useAccountApi();
  const leave = useLeave();
  const { block } = useLocalSearchParams<{ block?: string }>();
  if (api === null) return <AccountNeeded icon="key" leave={leave} />;
  return <DevicesScreen key={api.account} api={api} {...(block !== undefined && { block })} />;
}
