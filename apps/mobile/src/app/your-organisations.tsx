import { ForAccount } from "../components/ForAccount";
import { OrganisationsScreen } from "../organisations/OrganisationsScreen";

/** The account's organisations and its open invitations. The account screen leads here. */
export default function OrganisationsRoute() {
  return <ForAccount>{(api) => <OrganisationsScreen api={api} />}</ForAccount>;
}
