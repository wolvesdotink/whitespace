import { Redirect, useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { ConversationScreen } from "../../messages/ConversationScreen";
import { MESSAGES_PATH } from "../../messages/routes";

/** What the account and another one wrote to each other, at `/conversation/<account id>`. */
export default function ConversationRoute() {
  const { account } = useLocalSearchParams<{ account: string }>();
  return (
    <ForAccount>
      {(api) =>
        /^[0-9a-f]{32}$/.test(account) && account !== api.account ? (
          <ConversationScreen key={account} api={api} account={account} />
        ) : (
          <Redirect href={MESSAGES_PATH} />
        )
      }
    </ForAccount>
  );
}
