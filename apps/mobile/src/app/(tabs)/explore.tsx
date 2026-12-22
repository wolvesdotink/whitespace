import { AccountNeeded } from "../../components/AccountNeeded";
import { ExploreScreen } from "../../explore/ExploreScreen";
import { useAccountApi } from "../../session/SessionProvider";

/** Explore: search for people and a sample of recent posts. */
export default function ExploreTab() {
  const api = useAccountApi();
  if (api === null) return <AccountNeeded icon="compass" />;
  return <ExploreScreen key={api.account} api={api} />;
}
