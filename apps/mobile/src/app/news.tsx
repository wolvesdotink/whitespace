import { ForAccount } from "../components/ForAccount";
import { NewsScreen } from "../push/NewsScreen";

/** When the account's devices tell of something new. The account screen leads here. */
export default function NewsRoute() {
  return <ForAccount>{(api) => <NewsScreen api={api} />}</ForAccount>;
}
