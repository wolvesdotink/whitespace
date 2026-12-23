// Amounts, rates, months and days of the cost ledger, written for the reader's
// language with the platform's own formatting, and nothing computed on the
// way: no float holds an amount, and no time zone moves a date.

import type { IntlShape } from "react-intl";
import { type CalendarDay, type CalendarMonth, type Money, utcDate } from "./months";

/**
 * An amount in the reader's language, such as "€5,382.40" or "5.382,40 €":
 * exactly the characters the platform's currency formatting gives, so a
 * copied amount pastes as that amount. The screen keeps it on one line by
 * its layout.
 *
 * The platform formats a stand-in with as many digits, a 5 and zeros, and
 * the hub's own digits take their places one by one. So no `number` ever
 * holds the amount: a double rounds above 2^53 minor units, a decimal string
 * is read as a double by engines without Intl.NumberFormat v3, and Hermes,
 * the engine of the phones, formats no `bigint`.
 */
export function formatMoney(locale: string, money: Money): string {
  const { minor, currency, digits } = money;
  const negative = minor < 0n;
  const all = (negative ? -minor : minor).toString().padStart(digits + 1, "0");
  const standIn = Number(`5e${all.length - digits - 1}`);
  const format = new Intl.NumberFormat(locale, {
    style: "currency",
    currency,
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
  let place = 0;
  return format.format(negative ? -standIn : standIn).replace(/\d/g, () => all.charAt(place++));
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

/** A rate in hundredths of a percent, such as "8.25%". */
export function formatRate(intl: IntlShape, rate: number): string {
  return intl.formatNumber(rate / 10_000, { style: "percent", maximumFractionDigits: 2 });
}
