import { AccountNeeded } from "../../components/AccountNeeded";
import { FindByHandle } from "../../people/FindByHandle";
import { useSession } from "../../session/SessionProvider";

/** Explore. Until it exists, the one way to find someone: their handle. */
export default function ExploreScreen() {
  const { state } = useSession();
  if (state.status === "signed_in") return <FindByHandle />;
  return <AccountNeeded icon="compass" />;
}
