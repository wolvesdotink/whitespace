// Amounts, months and days of the cost ledger, written for the reader's
// language with the platform's own formatting, and nothing computed on the
// way: no float holds an amount, and no time zone moves a date.

import type { IntlShape } from "react-intl";
import { type CalendarDay, type CalendarMonth, type Money, utcDate } from "./months";

/** Holds the characters on either side of it on one line, and is not read aloud. */
const WORD_JOINER = "\u2060";

/**
 * An amount in the reader's language, such as "€5,382.40" or "5.382,40 €",
 * that no line break can split: the formatter's spaces become no-break
 * spaces, and a word joiner holds its minus sign to the currency or digits
 * beside it. A browser breaks after a hyphen-minus before "€", which left
 * the sign of "-€20.00" alone on a line, a dash before a positive amount.
 *
 * The platform formats the whole units as a `bigint`, which it groups
 * exactly at any size, and the fraction is the hub's own digits, put in the
 * place the platform gives them. So no `number` ever holds the amount: a
 * double rounds above 2^53 minor units, and a decimal string is read as a
 * double by engines without Intl.NumberFormat v3.
 */
export function formatMoney(locale: string, money: Money): string {
  const { minor, currency, digits } = money;
  const negative = minor < 0n;
  const magnitude = negative ? -minor : minor;
  const scale = 10n ** BigInt(digits);
  const units = magnitude / scale;
  const fraction = (magnitude % scale).toString().padStart(digits, "0");
  const format = new Intl.NumberFormat(locale, {
    style: "currency",
    currency,
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
  // A `bigint` has no negative zero, so a fall of less than one unit is
  // formatted as -1 for the sign's place, and its integer then put back to 0.
  const shown = negative ? -(units === 0n ? 1n : units) : units;
  const parts = format.formatToParts(shown);
  return parts
    .map((part, at) => {
      if (part.type === "fraction") return fraction;
      if (part.type === "integer" && units === 0n) return "0";
      if (part.type === "literal") return part.value.replace(/ /g, "\u00a0");
      if (part.type === "minusSign") {
        const before = at > 0 ? WORD_JOINER : "";
        const after = at < parts.length - 1 ? WORD_JOINER : "";
        return `${before}${part.value}${after}`;
      }
      return part.value;
    })
    .join("");
}

/**
 * A month of the hub, such as "November 2026", as a calendar month in UTC.
 * Read in the device's time zone, the first of a month at midnight UTC is
 * still the month before for a reader west of Greenwich.
 */
export function formatMonth(intl: IntlShape, month: CalendarMonth): string {
  return intl.formatDate(utcDate(month), { year: "numeric", month: "long", timeZone: "UTC" });
}

/** A day of the hub, such as "3 December 2026", as a calendar day in UTC. */
export function formatDay(intl: IntlShape, day: CalendarDay): string {
  return intl.formatDate(utcDate(day), { dateStyle: "long", timeZone: "UTC" });
}
