import type { MessageId } from "@whitespace/i18n";
import { Checkbox } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";

const PAID = {
  part: "collaborations.draft.paidLabel",
  partnership: "collaborations.partnership.label",
} as const satisfies Record<string, MessageId>;

/**
 * Whether the post or the story being written says it is advertising, with
 * the sentence of when that is needed, what everyone then reads on it, and
 * that it stays. `blockRef` hands the block to a screen that moves focus
 * itself. For what somebody pays for, `paidFor` says which: the label is on
 * and nobody takes it off, and the sentence says why.
 */
export function AdvertisingChoice({
  words,
  checked,
  paidFor = null,
  editable,
  onChange,
  blockRef,
}: {
  /** Whose words it uses: those for a post, or those for a story. */
  words: "compose" | "storyWriter";
  checked: boolean;
  /** The part of a collaboration that it is a draft of, if it has a price, or the partnership it counts for. */
  paidFor?: keyof typeof PAID | null;
  editable: boolean;
  onChange: (checked: boolean) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  return (
    <View ref={blockRef}>
      <Checkbox
        icon="megaphone"
        label={intl.formatMessage({ id: `${words}.advertising` })}
        checked={checked || paidFor !== null}
        onChange={onChange}
        disabled={!editable || paidFor !== null}
        hint={intl.formatMessage(
          { id: paidFor === null ? `${words}.advertisingWhy` : PAID[paidFor] },
          { label: intl.formatMessage({ id: "advertising.label" }) },
        )}
      />
    </View>
  );
}
