import { PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";

const SAYS = ["there", "empty", "waits", "others", "owner", "next"] as const;

/**
 * After the last step. The account is stored on this device by then, so whoever
 * closes the app here is signed in at the next start.
 */
export function YouAreBack({ onEnter }: { onEnter: () => void }) {
  const intl = useIntl();
  const head = useRef<FocusTarget>(null);
  useEffect(() => focus(head.current), []);
  return (
    <ActionScreen
      testID="way-back"
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "wayBack.next" })}
          onPress={onEnter}
        />
      }
    >
      <View ref={head} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "takeBack.back" })}
        </Text>
      </View>
      {SAYS.map((id) => (
        <Text key={id}>{intl.formatMessage({ id: `takeBack.${id}` })}</Text>
      ))}
    </ActionScreen>
  );
}
