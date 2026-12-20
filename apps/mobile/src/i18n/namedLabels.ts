// Buttons whose name for screen readers says more than their visible label
// (`PillButton`'s `name`), as pairs of messages. The name holds the label's
// words in every language, so speech input finds the button by what it
// shows; messages.test.ts checks each pair in each catalogue.

import type { MessageId } from "@whitespace/i18n";

export const NAMED_LABELS = {
  /** The toggle of a month's entries on the cost page, with the month in its name. */
  showEntries: { label: "costs.showEntered", name: "costs.showEnteredName" },
  hideEntries: { label: "costs.hideEntered", name: "costs.hideEnteredName" },
} as const satisfies Record<string, { label: MessageId; name: MessageId }>;
