import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { AccountPage } from "../../people/AccountPage";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Another account's page, at `/u/<handle>`. The optional `account` names
 * the account the link meant, so the page can tell a changed handle or a
 * deleted account from a handle nobody has.
 */
export default function AccountRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ handle: string; account?: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const handle = first(params.handle) ?? "";
  const account = first(params.account);
  return (
    <AccountPage
      key={`${api.account}/${handle}/${account ?? ""}`}
      api={api}
      handle={handle}
      {...(account !== undefined && { account })}
    />
  );
}

function first(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value;
}
