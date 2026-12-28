import type { IntlShape } from "react-intl";
import { isolate } from "../i18n/isolate";

/** What says of a post or a story that it is advertising. */
export type Advertised = {
  readonly paidPartnership: boolean;
  readonly markedAsAd?: true;
  /** Who paid for it, by the hub's word: an organisation with a public page. A preview names it without the way there. */
  readonly paidBy?: Pick<Payer, "name"> & Partial<Payer>;
};

export type Payer = { readonly id: string; readonly name: string };

/**
 * The words that say a post or a story is advertising: its author's label, with
 * who paid where the hub says so, or without one the platform's mark, which says
 * whose word it is. Null for neither.
 */
export function advertisingOf(content: Advertised, intl: IntlShape): string | null {
  if (!content.paidPartnership)
    return content.markedAsAd ? intl.formatMessage({ id: "advertising.marked" }) : null;
  return content.paidBy === undefined
    ? intl.formatMessage({ id: "advertising.label" })
    : intl.formatMessage({ id: "advertising.paidBy" }, { name: isolate(content.paidBy.name) });
}
