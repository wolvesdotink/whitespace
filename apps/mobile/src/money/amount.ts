import { formatCurrency } from "@whitespace/i18n/money";
import type { IntlShape } from "react-intl";

/**
 * The euro cents of an amount as a person types it, such as "10", "10,50" or
 * "10.50 €", or `null`. A thousands separator is refused, never guessed at:
 * "1.000" is a thousand to one reader and one to another.
 */
export function centsOf(text: string): number | null {
  const [, units, tenths = "", cents = ""] =
    /^\s*€?\s*(\d{1,6})(?:[.,](\d)(\d)?)?\s*€?\s*$/.exec(text) ?? [];
  if (units === undefined) return null;
  return Number(units) * 100 + Number(`${tenths || 0}${cents || 0}`);
}

/** Euro cents as a person would type them, for a field that `centsOf` reads. */
export const typed = (intl: IntlShape, cents: number) =>
  intl.formatNumber(cents / 100, {
    useGrouping: false,
    minimumFractionDigits: cents % 100 === 0 ? 0 : 2,
  });

/** Euro cents as a price in the reader's language. */
export const euros = (intl: IntlShape, cents: number) => formatCurrency(intl, cents / 100, "EUR");

/** The day of the next month on which a payment made today repeats, or that month's last day if it is shorter. */
export function inAMonth(): Date {
  const now = new Date(Date.now());
  const [year, month] = [now.getFullYear(), now.getMonth()];
  const last = new Date(year, month + 2, 0).getDate();
  return new Date(year, month + 1, Math.min(now.getDate(), last));
}

/** What the platform keeps of `amount`, rounded down as the hub does, and what it leaves, both in cents. */
export function shares(amount: number, commission: number) {
  const kept = Math.floor((amount * commission) / 10_000);
  return { kept, left: amount - kept };
}
