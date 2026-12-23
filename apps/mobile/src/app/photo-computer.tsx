import { ForAccount } from "../components/ForAccount";
import { OWN_COMPUTER_OPEN } from "../node/open";
import { PhotoComputerScreen } from "../node/PhotoComputer";
import NotFoundScreen from "./+not-found";

/** The account's own computer for photos. The account screen leads here, once it is open. */
export default function PhotoComputerRoute() {
  if (!OWN_COMPUTER_OPEN) return <NotFoundScreen />;
  return <ForAccount>{(api) => <PhotoComputerScreen api={api} />}</ForAccount>;
}
