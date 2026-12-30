import { IconButton } from "@whitespace/ui";
import { useIntl } from "react-intl";

/** The way back from a screen, the same round button on each. */
export function BackButton({ onPress, disabled }: { onPress: () => void; disabled?: boolean }) {
  const intl = useIntl();
  return (
    <IconButton
      icon="back"
      variant="soft"
      label={intl.formatMessage({ id: "common.back" })}
      onPress={onPress}
      {...(disabled !== undefined && { disabled })}
    />
  );
}
