import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { useAccountApi } from "../../../session/SessionProvider";

/** The form that reports what the other side wrote in a request, at `/report/request/<request id>`. */
export default function ReportRequestRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ request: string }>();
  if (api === null) return null;
  const { request: named } = params;
  const request = Array.isArray(named) ? (named[0] ?? "") : named;
  return (
    <ReportScreen
      key={`${api.account}/${request}`}
      api={api}
      subject={{ kind: "request", request }}
    />
  );
}
