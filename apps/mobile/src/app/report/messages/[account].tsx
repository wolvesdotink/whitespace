import { Redirect, useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../../components/ForAccount";
import { ReportMessagesScreen } from "../../../messages/ReportMessagesScreen";
import { MESSAGES_PATH } from "../../../messages/routes";

/** The form that reports messages of an account, at `/report/messages/<account id>`. */
export default function ReportMessagesRoute() {
  const { account } = useLocalSearchParams<{ account: string }>();
  return (
    <ForAccount>
      {(api) =>
        /^[0-9a-f]{32}$/.test(account) && account !== api.account ? (
          <ReportMessagesScreen key={account} api={api} account={account} />
        ) : (
          <Redirect href={MESSAGES_PATH} />
        )
      }
    </ForAccount>
  );
}
