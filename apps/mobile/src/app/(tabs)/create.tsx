import { AccountNeeded } from "../../components/AccountNeeded";
import { ComposeScreen } from "../../compose/ComposeScreen";
import { useSession } from "../../session/SessionProvider";

/** Writes a text post as the signed-in account. */
export default function CreateScreen() {
  const { state } = useSession();
  if (state.status === "signed_in")
    return <ComposeScreen key={state.api.account} api={state.api} />;
  return <AccountNeeded icon="create" />;
}
