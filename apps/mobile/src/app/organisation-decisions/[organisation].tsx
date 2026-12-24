import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { StatementsScreen } from "../../statements/StatementsScreen";

/** The decisions of moderators about an organisation, at `/organisation-decisions/<organisation id>`. */
export default function OrganisationDecisionsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>{(api) => <StatementsScreen key={id} api={api} organisation={id} />}</ForAccount>
  );
}
