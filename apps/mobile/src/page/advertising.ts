import type { MessageId } from "@whitespace/i18n";

/**
 * The words that say a post or a story is advertising: its author's label, or
 * without one the platform's mark, which says whose word it is. Null for neither.
 */
export function advertisingOf(content: {
  readonly paidPartnership: boolean;
  readonly markedAsAd?: true;
}): MessageId | null {
  if (content.paidPartnership) return "advertising.label";
  return content.markedAsAd ? "advertising.marked" : null;
}
