import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { Platform, Share } from "react-native";

const web = Platform.OS === "web";

/**
 * Hands `text` to the clipboard in a browser, and to the system's share sheet, which can copy it, on iOS and Android.
 * Says whether it went there. Only iOS tells that the person closed the sheet.
 */
export async function handOver(
  text: string,
): Promise<{ readonly done: boolean; readonly said: MessageId | null }> {
  try {
    if (!web) {
      const { action } = await Share.share({ message: text });
      return { done: action !== Share.dismissedAction, said: null };
    }
    await navigator.clipboard.writeText(text);
    return { done: true, said: "organisation.copied" };
  } catch {
    return { done: false, said: "organisation.copyFailed" };
  }
}

/** A button that copies `text`, and says whether it did, `onDone` too. Its label can name `what` it copies. */
export function CopyButton({
  text,
  copy,
  share,
  what = "",
  onDone,
}: { text: string; what?: string; onDone?: () => void } & Record<"copy" | "share", MessageId>) {
  const intl = useIntl();
  const [said, setSaid] = useState<MessageId | null>(null);
  return (
    <>
      <PillButton
        label={intl.formatMessage({ id: web ? copy : share }, { what })}
        onPress={() => {
          // Emptied first, or a second copy would change nothing to announce.
          setSaid(null);
          void handOver(text).then((over) => {
            setSaid(over.said);
            if (over.done) onDone?.();
          });
        }}
      />
      <Text variant="caption" aria-live="polite">
        {said === null ? "" : intl.formatMessage({ id: said })}
      </Text>
    </>
  );
}
