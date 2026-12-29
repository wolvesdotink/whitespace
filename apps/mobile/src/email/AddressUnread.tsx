import { PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useIntl } from "react-intl";
import { useRead } from "../money/useRead";
import type { AccountApi } from "../session/controller";
import { EMAIL_PATH } from "./email";
import { WAY_BACK_OFFERED } from "./offered";

/**
 * Stands under a new key for the account that said nothing of the address,
 * because the hub or this device could not read it. It reads it again, and says
 * nothing where the account has none.
 */
export function AddressUnread({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const { navigate } = useRouter();
  const [answer] = useRead(api.email.read);
  if (answer === null || (answer.ok && answer.value?.address?.use !== null)) return null;
  return (
    <>
      <Text role="alert">
        {intl.formatMessage({ id: answer.ok ? "email.unconfirmed" : "email.unread" })}{" "}
        {WAY_BACK_OFFERED && intl.formatMessage({ id: "email.wayOff" })}
      </Text>
      <PillButton
        label={intl.formatMessage({ id: "email.look" })}
        onPress={() => navigate(EMAIL_PATH)}
      />
    </>
  );
}
