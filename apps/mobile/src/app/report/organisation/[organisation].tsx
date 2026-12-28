import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { keptReport } from "../../../report/report";
import { useAccountApi } from "../../../session/SessionProvider";

/** The form that reports an organisation's page, at `/report/organisation/<organisation id>`. */
export default function ReportOrganisationRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ organisation: string }>();
  if (api === null) return null;
  const { organisation: named } = params;
  const organisation = Array.isArray(named) ? (named[0] ?? "") : named;
  return (
    <ReportScreen
      key={`${api.account}/${organisation}`}
      api={api}
      subject={{ kind: "organisation", organisation }}
      kept={keptReport(api, `organisation:${organisation}`)}
    />
  );
}
