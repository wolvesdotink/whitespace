import type { AdminMessageId } from "@whitespace/i18n/admin";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";

/** A button that copies `text`, and says whether it did, in sight and to screen readers. */
export function CopyButton({
  text,
  action,
  copied,
  failed,
  name = (label) => label,
}: {
  text: string;
  /** The name screen readers hear, for a button that stands on the page more than once. */
  name?: (label: string) => string;
} & Record<"action" | "copied" | "failed", AdminMessageId>) {
  const t = useText();
  const { announce } = useDevice();
  const [said, setSaid] = useState<AdminMessageId | null>(null);
  const say = (message: AdminMessageId) => {
    announce(message);
    setSaid(message);
  };
  const copy = async () => {
    try {
      // A page without a safe connection has no clipboard, and then this throws.
      await navigator.clipboard.writeText(text);
      say(copied);
    } catch {
      say(failed);
    }
  };
  return (
    <View style={{ alignItems: "flex-start" }}>
      <PillButton label={t(action)} name={name(t(action))} onPress={copy} />
      {said !== null && <Text variant="caption">{t(said)}</Text>}
    </View>
  );
}
