import { FreeSoftware, IconButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { useLeave } from "../people/useLeave";

/** The licences of Whitespace and of the free software in it. Public, as the legal texts are. */
export default function FreeSoftwareScreen() {
  const intl = useIntl();
  return (
    <ActionScreen testID="free-software">
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={useLeave()}
      />
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "freeSoftware.title" })}
      </Text>
      <FreeSoftware
        source={process.env.EXPO_PUBLIC_SOURCE_URL}
        version={process.env.EXPO_PUBLIC_VERSION}
        say={(word, values) => intl.formatMessage({ id: `freeSoftware.${word}` }, values)}
      />
    </ActionScreen>
  );
}
