import { ForAccount } from "../components/ForAccount";
import { GivenScreen } from "../money/SupportLists";

/** What the signed-in account gave, with its receipts. The account screen leads here. */
export default function GivenRoute() {
  return <ForAccount>{(api) => <GivenScreen api={api} />}</ForAccount>;
}
