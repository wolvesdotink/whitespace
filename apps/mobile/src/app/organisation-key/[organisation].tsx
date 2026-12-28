import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { MainKeyScreen } from "../../voice/MainKeyScreen";

/** The main key of an organisation, at `/organisation-key/<organisation id>`. */
export default function OrganisationKeyRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return <ForAccount>{(api) => <MainKeyScreen key={id} api={api} id={id} />}</ForAccount>;
}
