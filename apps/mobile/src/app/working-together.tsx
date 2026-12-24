import { useLocalSearchParams } from "expo-router";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { organisationIn } from "../collaborations/routes";
import { ForAccount } from "../components/ForAccount";

/**
 * The requests to work together, sent and received. The account screen leads
 * here, and with `?organisation=` the page of that organisation for its members.
 */
export default function RequestsRoute() {
  const organisation = organisationIn(useLocalSearchParams());
  return (
    <ForAccount>
      {(api) => <RequestsScreen key={organisation} api={api} organisation={organisation} />}
    </ForAccount>
  );
}
