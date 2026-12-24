import { useLocalSearchParams } from "expo-router";
import { AskOrganisationScreen } from "../../collaborations/AskScreen";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";

/** Asks the organisation with this id to work together. Its public page leads here. */
export default function AskOrganisationRoute() {
  const id = organisationIn(useLocalSearchParams()) ?? "";
  return <ForAccount>{(api) => <AskOrganisationScreen key={id} api={api} id={id} />}</ForAccount>;
}
