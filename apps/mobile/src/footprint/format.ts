// Byte amounts for people, and what they cost. The hub's amounts can exceed 2^53, so they stay
// `bigint` until only the digits on screen are left.

import type { IntlShape } from "react-intl";
import {
  type CalendarDay,
  type Money,
  PRICE_DIGITS,
  type UnitPrices,
  utcDate,
} from "../costs/months";

const SECONDS_PER_DAY = 86_400;

/** The average bytes stored over `days` days of `byteSeconds` in all, rounded down. */
export function averageBytes(byteSeconds: bigint, days = 1): bigint {
  return byteSeconds / BigInt(SECONDS_PER_DAY * days);
}

const UNITS = [
  [1_000_000_000n, "GB"],
  [1_000_000n, "MB"],
  [1_000n, "KB"],
] as const;

/** Whole bytes as "1.2 GB", "340.5 MB" or "42 bytes" in the reader's language, rounded down. */
export function formatBytes(intl: IntlShape, bytes: bigint): string {
  for (const [size, unit] of UNITS) {
    if (bytes < size) continue;
    const amount = intl.formatNumber(Number((bytes * 10n) / size) / 10, {
      minimumFractionDigits: 1,
      maximumFractionDigits: 1,
    });
    return `${amount}\u00a0${unit}`;
  }
  return intl.formatMessage({ id: "footprint.bytes" }, { count: Number(bytes) });
}

/** How many calendar days `first` to `last` are, both included. */
export function daysBetween(first: CalendarDay, last: CalendarDay): number {
  const milliseconds = utcDate(last).getTime() - utcDate(first).getTime();
  return milliseconds / (SECONDS_PER_DAY * 1000) + 1;
}

/**
 * What keeping `byteSeconds` and serving `served` bytes over `days` days comes
 * to in a month of 30 such days, at `prices`, to the nearest minor unit. With
 * `under` it is less than `amount`, the smallest amount of the currency.
 */
export function monthlyCost(
  byteSeconds: bigint,
  served: bigint,
  days: number,
  { storedGbMonth, servedGb, digits }: UnitPrices,
): { amount: Money; under: boolean } {
  const exact = ({ minor, digits: own }: Money) => minor * BigInt(10 ** (PRICE_DIGITS - own));
  const cost =
    byteSeconds * exact(storedGbMonth) + served * BigInt(30 * SECONDS_PER_DAY) * exact(servedGb);
  const one =
    BigInt(SECONDS_PER_DAY * days) * 1_000_000_000n * BigInt(10 ** (PRICE_DIGITS - digits));
  const under = cost > 0n && cost < one;
  const minor = under ? 1n : (cost + one / 2n) / one;
  return { amount: { minor, currency: storedGbMonth.currency, digits }, under };
}
