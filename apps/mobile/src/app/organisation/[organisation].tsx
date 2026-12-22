import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { OrganisationScreen } from "../../organisations/OrganisationScreen";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/** One organisation of the account, at `/organisation/<organisation id>`. */
export default function OrganisationRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ organisation: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  const id = Array.isArray(params.organisation)
    ? (params.organisation[0] ?? "")
    : params.organisation;
  return <OrganisationScreen key={`${api.account}/${id}`} api={api} id={id} />;
}
