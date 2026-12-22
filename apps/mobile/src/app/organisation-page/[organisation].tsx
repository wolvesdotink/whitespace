import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { PublicPageScreen } from "../../organisations/PublicPageScreen";

/** The public page of an organisation, at `/organisation-page/<organisation id>`. */
export default function OrganisationPageRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <PublicPageScreen key={id} api={api} id={id} />}</ForAccount>;
}
