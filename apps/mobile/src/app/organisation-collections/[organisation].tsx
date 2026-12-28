import { useLocalSearchParams } from "expo-router";
import { OwnCollectionsScreen } from "../../collections/OwnCollections";
import { ForAccount } from "../../components/ForAccount";

/** The collections that show a post of an organisation, at `/organisation-collections/<organisation id>`. */
export default function OrganisationCollectionsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>
      {(api) => <OwnCollectionsScreen key={id} api={api} organisation={id} />}
    </ForAccount>
  );
}
