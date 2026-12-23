import { ForAccount } from "../components/ForAccount";
import { MonthlyScreen } from "../money/MonthlyScreen";

/** What the signed-in account gives each month. "Support you gave" and the notifications lead here. */
export default function MonthlyRoute() {
  return <ForAccount>{(api) => <MonthlyScreen api={api} />}</ForAccount>;
}
