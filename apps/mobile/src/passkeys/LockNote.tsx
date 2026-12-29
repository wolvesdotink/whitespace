import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import type { ScreenLock } from "../session/screenLock";

/** Says beside an act with the key on this device that a phone without a screen lock cannot ask who holds it. */
export function LockNote({ lock }: { lock: ScreenLock | undefined }) {
  const intl = useIntl();
  if (lock?.isMissing() !== true) return null;
  return <Text testID="no-lock">{intl.formatMessage({ id: "passkey.noLock" })}</Text>;
}
