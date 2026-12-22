import { ReadersScreen } from "../account/Readers";
import { ForAccount } from "../components/ForAccount";

/** Who can see what the signed-in account publishes. The account screen leads here. */
export default function WhoCanSeeScreen() {
  return <ForAccount>{(api) => <ReadersScreen api={api} />}</ForAccount>;
}
