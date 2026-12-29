import { AccountNeeded } from "../components/AccountNeeded";
import { PasskeysScreen } from "../passkeys/PasskeysScreen";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The passkeys that open the account. The account screen and a notice lead here. */
export default function PasskeysRoute() {
  const api = useAccountApi();
  const leave = useLeave("/account");
  if (api === null) return <AccountNeeded icon="key" leave={leave} />;
  return <PasskeysScreen key={api.account} api={api} />;
}
