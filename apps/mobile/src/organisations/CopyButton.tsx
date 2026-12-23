import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { Platform, Share } from "react-native";

const web = Platform.OS === "web";

/** Hands `text` to the clipboard in a browser, and to the system's share sheet, which can copy it, on iOS and Android. */
export async function handOver(text: string): Promise<MessageId | null> {
  try {
    if (!web) {
      await Share.share({ message: text });
      return null;
    }
    await navigator.clipboard.writeText(text);
    return "organisation.copied";
  } catch {
    return "organisation.copyFailed";
  }
}

/** A button that copies `text`, and says whether it did. */
export function CopyButton({
  text,
  copy,
  share,
}: { text: string } & Record<"copy" | "share", MessageId>) {
  const intl = useIntl();
  const [said, setSaid] = useState<MessageId | null>(null);
  return (
    <>
      <PillButton
        label={intl.formatMessage({ id: web ? copy : share })}
        onPress={() => {
          // Emptied first, or a second copy would change nothing to announce.
          setSaid(null);
          void handOver(text).then(setSaid);
        }}
      />
      <Text variant="caption" aria-live="polite">
        {said === null ? "" : intl.formatMessage({ id: said })}
      </Text>
    </>
  );
}
