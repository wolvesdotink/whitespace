import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { NotificationsScreen } from "../../notifications/NotificationsScreen";

/** The notifications of an organisation, at `/organisation-inbox/<organisation id>`. */
export default function OrganisationInboxRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>{(api) => <NotificationsScreen key={id} api={api} organisation={id} />}</ForAccount>
  );
}
