import { Panel, Text } from "@whitespace/ui";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import type { AccountApi } from "../session/controller";
import { useAccountApi } from "../session/SessionProvider";

/**
 * The screen of the account that comes back from the payment provider. The
 * browser a phone opened has no account, so there it says to go back to the app.
 */
export function FromProvider({ children }: { children: (api: AccountApi) => ReactNode }) {
  const intl = useIntl();
  const api = useAccountApi();
  if (api !== null) return children(api);
  return (
    <ActionScreen testID="from-provider">
      <Panel gap="lg">
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "money.back.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "money.back.body" })}</Text>
      </Panel>
    </ActionScreen>
  );
}
