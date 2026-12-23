import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ActionScreen } from "../../components/ActionScreen";
import { ReceiveScreen } from "../../money/ReceiveScreen";
import { useAccountApi } from "../../session/SessionProvider";

/**
 * Where the payment provider sends the browser back from setting up to receive
 * money. The browser a phone opened has no account, so there it says to go
 * back to the app.
 */
export default function FromProviderRoute() {
  const intl = useIntl();
  const api = useAccountApi();
  if (api !== null) return <ReceiveScreen key={api.account} api={api} />;
  return (
    <ActionScreen testID="from-provider">
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "money.back.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "money.back.body" })}</Text>
      </Panel>
    </ActionScreen>
  );
}
