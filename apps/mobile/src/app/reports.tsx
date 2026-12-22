import { ReportsScreen } from "../reports/ReportsScreen";
import { useAccountApi } from "../session/SessionProvider";

/** The signed-in account's reports and what became of each. */
export default function ReportsRoute() {
  const api = useAccountApi();
  if (api === null) return null;
  return <ReportsScreen key={api.account} api={api} />;
}
