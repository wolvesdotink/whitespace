import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { keptReport } from "../../../report/report";
import { useAccountApi } from "../../../session/SessionProvider";

/** The form that reports a profile, at `/report/profile/<account id>`. */
export default function ReportProfileRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ account: string }>();
  if (api === null) return null;
  const account = Array.isArray(params.account) ? (params.account[0] ?? "") : params.account;
  return (
    <ReportScreen
      key={`${api.account}/${account}`}
      api={api}
      subject={{ kind: "profile", account }}
      kept={keptReport(api, `profile:${account}`)}
    />
  );
}
