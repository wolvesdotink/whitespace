import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { SupportersScreen } from "../../money/Supporters";
import { useLeave } from "../../people/useLeave";
import { useReaderApi } from "../../session/SessionProvider";

/** Who supports an account, at `/supporters/<account id>`, also for a visitor. The account's page leads here. */
export default function SupportersRoute() {
  const api = useReaderApi();
  const { account } = useLocalSearchParams<{ account: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <SupportersScreen key={`${api.account}/${account}`} api={api} account={account} />;
}
