import { useEffect } from "react";
import { useIntl } from "react-intl";
import { AccessibilityInfo, Platform, Text, View } from "react-native";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";

/**
 * Reads out the account's last announcement, politely, as a live region
 * that only screen readers perceive. iOS has no live regions, so there the
 * text is announced directly. It sits once at the root, over every screen.
 */
export function Announcements({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const current = useSnapshot(storesFor(api).announcer);
  const text = current === null ? "" : intl.formatMessage({ id: current.message }, current.values);
  const id = current?.id ?? null;
  // Keyed on the announcement, not its text: the same sentence said twice is spoken twice.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `text` follows `id`; a new locale alone says nothing new.
  useEffect(() => {
    if (Platform.OS === "ios" && id !== null && text !== "") {
      // Queued: two searches can answer at once, and each is heard.
      AccessibilityInfo.announceForAccessibilityWithOptions(text, { queue: true });
    }
  }, [id]);
  return (
    <View
      testID="announcements"
      aria-live="polite"
      pointerEvents="none"
      style={{ position: "absolute", width: 1, height: 1, overflow: "hidden", opacity: 0 }}
    >
      {current !== null && <Text key={current.id}>{text}</Text>}
    </View>
  );
}
