import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { OrganisationScreen } from "../../organisations/OrganisationScreen";

/** One organisation of the account, at `/organisation/<organisation id>`. */
export default function OrganisationRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <OrganisationScreen key={id} api={api} id={id} />}</ForAccount>;
}
