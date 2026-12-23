import { ForAccount } from "../components/ForAccount";
import { ReceivedScreen } from "../money/SupportLists";

/** What the signed-in account got from others. The account screen and a notification lead here. */
export default function ReceivedRoute() {
  return <ForAccount>{(api) => <ReceivedScreen api={api} />}</ForAccount>;
}
