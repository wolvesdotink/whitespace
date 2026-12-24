import { useLocalSearchParams } from "expo-router";
import { ExportScreen } from "../../account/ExportScreen";
import { ForAccount } from "../../components/ForAccount";

/** Exports an organisation's data for an owner, at `/organisation-export/<organisation id>`. */
export default function OrganisationExportRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <ExportScreen key={id} api={api} organisation={id} />}</ForAccount>;
}
