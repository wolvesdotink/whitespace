// Byte amounts for people. The hub's amounts can exceed 2^53, so they stay
// `bigint` until only the digits on screen are left.

import type { IntlShape } from "react-intl";
import { type CalendarDay, utcDate } from "../costs/months";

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
