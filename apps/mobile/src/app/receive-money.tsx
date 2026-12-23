import { ForAccount } from "../components/ForAccount";
import { ReceiveScreen } from "../money/ReceiveScreen";

/** Setting up to receive money. The account screen leads here. */
export default function ReceiveMoneyRoute() {
  return <ForAccount>{(api) => <ReceiveScreen api={api} />}</ForAccount>;
}
