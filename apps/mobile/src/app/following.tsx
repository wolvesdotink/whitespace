import { AccountNeeded } from "../components/AccountNeeded";
import { PeopleList } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The account's own list of the accounts it follows. Only its own profile leads here. */
export default function FollowingScreen() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <PeopleList key={api.account} api={api} list="following" />;
}
