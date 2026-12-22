import { AccountNeeded } from "../components/AccountNeeded";
import { OrganisationsScreen } from "../organisations/OrganisationsScreen";
import { useLeave } from "../people/useLeave";
import { useAccountApi } from "../session/SessionProvider";

/** The account's organisations and its open invitations. The account screen leads here. */
export default function OrganisationsRoute() {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <OrganisationsScreen key={api.account} api={api} />;
}
