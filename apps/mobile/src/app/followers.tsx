import { AccountNeeded } from "../components/AccountNeeded";
import { PeopleList } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The account's own list of the accounts that follow it. Only its own profile leads here. */
export default function FollowersScreen() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <PeopleList key={api.account} api={api} list="followers" />;
}
