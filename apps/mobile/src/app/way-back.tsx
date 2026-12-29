import { useLeave } from "../people/useLeave";
import { useSession } from "../session/SessionProvider";
import { WayBackScreen } from "../wayBack/WayBackScreen";

/** Open only while this device holds no account. */
export default function WayBackRoute() {
  const { actions } = useSession();
  const leave = useLeave("/sign-in");
  const api = actions.wayBack();
  return api && <WayBackScreen api={api} onBack={leave} />;
}
