import { AccountNeeded } from "../../components/AccountNeeded";
import { OwnProfileScreen } from "../../profile/OwnProfileScreen";
import { useSession } from "../../session/SessionProvider";

/**
 * The signed-in account's profile. Where this build cannot hold an account,
 * the tab says so and why.
 */
export default function ProfileScreen() {
  const { state } = useSession();
  if (state.status === "signed_in")
    return <OwnProfileScreen key={state.api.account} api={state.api} />;
  return <AccountNeeded icon="user" />;
}
