import { Checkbox } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";

/**
 * Whether the post or the story being written says it is advertising, with
 * the sentence of when that is needed, what everyone then reads on it, and
 * that it stays. `blockRef` hands the block to a screen that moves focus
 * itself. For a part with a price the label is on and nobody takes it off,
 * and the sentence says why.
 */
export function AdvertisingChoice({
  words,
  checked,
  isPaidPart = false,
  editable,
  onChange,
  blockRef,
}: {
  /** Whose words it uses: those for a post, or those for a story. */
  words: "compose" | "storyWriter";
  checked: boolean;
  /** Whether it is the draft of a part of a collaboration that the other side pays for. */
  isPaidPart?: boolean;
  editable: boolean;
  onChange: (checked: boolean) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  return (
    <View ref={blockRef}>
      <Checkbox
        label={intl.formatMessage({ id: `${words}.advertising` })}
        checked={checked || isPaidPart}
        onChange={onChange}
        disabled={!editable || isPaidPart}
        hint={intl.formatMessage(
          { id: isPaidPart ? "collaborations.draft.paidLabel" : `${words}.advertisingWhy` },
          { label: intl.formatMessage({ id: "advertising.label" }) },
        )}
      />
    </View>
  );
}
