import { AccountNeeded } from "../components/AccountNeeded";
import { NewOrganisationScreen } from "../organisations/NewOrganisationScreen";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The form that makes an organisation. */
export default function NewOrganisationRoute() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <NewOrganisationScreen key={api.account} api={api} />;
}
