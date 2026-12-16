import { useLocalSearchParams } from "expo-router";
import { AccountPage } from "../../people/AccountPage";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Another account's page, at `/u/<handle>`. The optional `account` names
 * the account the link meant, so the page can tell a changed handle or a
 * deleted account from a handle nobody has.
 */
export default function AccountRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ handle: string; account?: string }>();
  if (api === null) return null;
  const handle = first(params.handle) ?? "";
  const account = first(params.account);
  return (
    <AccountPage
      key={`${handle}/${account ?? ""}`}
      api={api}
      handle={handle}
      {...(account !== undefined && { account })}
    />
  );
}

function first(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value;
}
