import { AccountNeeded } from "../../components/AccountNeeded";
import { ExploreScreen } from "../../explore/ExploreScreen";
import { useSession } from "../../session/SessionProvider";

/** Explore: search for people and a sample of recent posts. */
export default function ExploreTab() {
  const { state } = useSession();
  if (state.status === "signed_in") return <ExploreScreen api={state.api} />;
  return <AccountNeeded icon="compass" />;
}
