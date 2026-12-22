import { AccountNeeded } from "../../components/AccountNeeded";
import { SearchPeople } from "../../people/SearchPeople";
import { useSession } from "../../session/SessionProvider";

/** Explore: search for people by name or handle. */
export default function ExploreScreen() {
  const { state } = useSession();
  if (state.status === "signed_in") return <SearchPeople api={state.api} />;
  return <AccountNeeded icon="compass" />;
}
