import { useLocalSearchParams } from "expo-router";
import { AccountNeeded } from "../../components/AccountNeeded";
import { useLeave } from "../../people/useLeave";
import { useAccountApi } from "../../session/SessionProvider";
import { StoriesScreen } from "../../stories/StoriesScreen";

/**
 * An account's live stories, at `/account-stories/<account id>`. An
 * address for no account id at all gets the answer of an account that does
 * not exist, without a request.
 */
export default function StoriesRoute() {
  const api = useAccountApi();
  const params = useLocalSearchParams<{ account: string }>();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="user" leave={leave} />;
  const account = Array.isArray(params.account) ? (params.account[0] ?? "") : params.account;
  return <StoriesScreen key={`${api.account}/${account}`} api={api} account={account} />;
}
