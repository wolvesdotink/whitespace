import { ForAccount } from "../components/ForAccount";
import { NewOrganisationScreen } from "../organisations/NewOrganisationScreen";

/** The form that makes an organisation. */
export default function NewOrganisationRoute() {
  return <ForAccount>{(api) => <NewOrganisationScreen api={api} />}</ForAccount>;
}
