import { PeopleList } from "../people/PeopleList";
import { useAccountApi } from "../session/SessionProvider";

/** The account's own list of the accounts it follows. Only its own profile leads here. */
export default function FollowingScreen() {
  const api = useAccountApi();
  if (api === null) return null;
  return <PeopleList api={api} list="following" />;
}
