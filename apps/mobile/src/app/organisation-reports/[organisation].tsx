import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ReportsScreen } from "../../reports/ReportsScreen";

/** What an organisation reported, at `/organisation-reports/<organisation id>`. */
export default function OrganisationReportsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <ReportsScreen key={id} api={api} organisation={id} />}</ForAccount>;
}
