import { AccountNeeded } from "../../components/AccountNeeded";
import { FeedScreen } from "../../feed/FeedScreen";
import { useSession } from "../../session/SessionProvider";

/** The following feed of the signed-in account. */
export default function HomeScreen() {
  const { state } = useSession();
  if (state.status === "signed_in") return <FeedScreen key={state.api.account} api={state.api} />;
  return <AccountNeeded icon="home" testID="home" />;
}
