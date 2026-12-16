import { PeopleList } from "../people/PeopleList";
import { useAccountApi } from "../session/SessionProvider";

/** The account's own list of the accounts that follow it. Only its own profile leads here. */
export default function FollowersScreen() {
  const api = useAccountApi();
  if (api === null) return null;
  return <PeopleList api={api} list="followers" />;
}
