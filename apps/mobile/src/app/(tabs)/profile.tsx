import { Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { AccountNeeded } from "../../components/AccountNeeded";
import { useLinkTo } from "../../navigation/useLinkTo";
import { OwnProfileScreen } from "../../profile/OwnProfileScreen";
import { useSession } from "../../session/SessionProvider";

/**
 * The signed-in account's profile. Where this build cannot hold an account,
 * the tab says so and why.
 */
export default function ProfileScreen() {
  const { state } = useSession();
  if (state.status === "signed_in")
    return (
      <OwnProfileScreen
        key={state.api.account}
        api={state.api}
        {...(state.phraseDue && !state.waySaved && { reminder: <WayBackReminder /> })}
      />
    );
  return <AccountNeeded icon="user" />;
}

/** Stays until the account has a passkey or a key file, or the person wrote down their recovery phrase. */
function WayBackReminder() {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="md" testID="phrase-reminder">
      <Text>{intl.formatMessage({ id: "account.phraseDue" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "account.keep" })}
        {...linkTo("/recovery-phrase")}
      />
    </Panel>
  );
}
