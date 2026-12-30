import { AccountNeeded } from "../components/AccountNeeded";
import { BlockedList } from "../people/BlockedList";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The accounts this account blocks. Only its own profile leads here. */
export default function BlockedAccountsScreen() {
  const api = useAccountApi();
  const leave = useLeave("/account");
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <BlockedList key={api.account} api={api} />;
}
