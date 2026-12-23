import { AccountNeeded } from "../components/AccountNeeded";
import { NodeList } from "../people/NodeList";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** From whose own computers the app loads media. The account screen leads here once there is one. */
export default function OwnComputersScreen() {
  const api = useAccountApi();
  const leave = useLeave("/account");
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <NodeList key={api.account} api={api} />;
}
