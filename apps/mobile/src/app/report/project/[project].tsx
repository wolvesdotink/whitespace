import { useLocalSearchParams } from "expo-router";
import { ReportScreen } from "../../../report/ReportScreen";
import { keptReport } from "../../../report/report";
import { useAccountApi } from "../../../session/SessionProvider";

/** The form that reports a project's page, at `/report/project/<project id>`. */
export default function ReportProjectRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ project: string }>();
  if (api === null) return null;
  const { project: named } = params;
  const project = Array.isArray(named) ? (named[0] ?? "") : named;
  return (
    <ReportScreen
      key={`${api.account}/${project}`}
      api={api}
      subject={{ kind: "project", project }}
      kept={keptReport(api, `project:${project}`)}
    />
  );
}
