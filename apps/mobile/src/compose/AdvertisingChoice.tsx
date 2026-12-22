import { Checkbox, Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";

/**
 * Whether the post or the story being written says it is advertising, with
 * the sentence of when that is needed, what everyone then reads on it, and
 * that it stays. `blockRef` hands the block to a screen that moves focus
 * itself.
 */
export function AdvertisingChoice({
  words,
  checked,
  editable,
  onChange,
  blockRef,
}: {
  /** Whose words it uses: those for a post, or those for a story. */
  words: "compose" | "storyWriter";
  checked: boolean;
  editable: boolean;
  onChange: (checked: boolean) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View ref={blockRef} style={{ gap: theme.space.sm }}>
      <Checkbox
        label={intl.formatMessage({ id: `${words}.advertising` })}
        checked={checked}
        onChange={onChange}
        disabled={!editable}
      />
      <Text variant="caption" tone="muted">
        {intl.formatMessage(
          { id: `${words}.advertisingWhy` },
          { label: intl.formatMessage({ id: "advertising.label" }) },
        )}
      </Text>
    </View>
  );
}
