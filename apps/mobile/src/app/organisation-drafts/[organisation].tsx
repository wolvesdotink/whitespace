import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { SharedDraftsScreen } from "../../organisations/SharedDraftsScreen";

/** The drafts that the members of an organisation share, at `/organisation-drafts/<organisation id>`. */
export default function OrganisationDraftsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>{(api) => <SharedDraftsScreen key={id} api={api} organisation={id} />}</ForAccount>
  );
}
