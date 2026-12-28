import { useLocalSearchParams } from "expo-router";
import { ActsForOne } from "../../../collaborations/ActsFor";
import { organisationIn } from "../../../collaborations/routes";
import { ReportScreen } from "../../../report/ReportScreen";
import { keptReport } from "../../../report/report";
import { useAccountApi } from "../../../session/SessionProvider";

/**
 * The form that reports what the other side wrote in a request, at
 * `/report/request/<request id>`, and with `?organisation=` for that
 * organisation.
 */
export default function ReportRequestRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ request: string; organisation?: string }>();
  if (api === null) return null;
  const { request: named } = params;
  const request = Array.isArray(named) ? (named[0] ?? "") : named;
  const organisation = organisationIn(params);
  return (
    <ReportScreen
      key={`${api.account}/${request}/${organisation}`}
      subject={{ kind: "request", request }}
      kept={keptReport(api, `request:${request}:${organisation}`)}
      {...(organisation === null
        ? { api }
        : {
            api: { reportPost: (report) => api.reportPost(report, organisation) },
            actsFor: <ActsForOne api={api} organisation={organisation} />,
          })}
    />
  );
}
