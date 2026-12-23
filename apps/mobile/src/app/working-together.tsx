import { RequestsScreen } from "../collaborations/RequestsScreen";
import { ForAccount } from "../components/ForAccount";

/** The requests to work together, sent and received. The account screen leads here. */
export default function RequestsRoute() {
  return <ForAccount>{(api) => <RequestsScreen api={api} />}</ForAccount>;
}
