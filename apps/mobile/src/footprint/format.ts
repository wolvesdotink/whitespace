// Byte amounts for people: byte-seconds to an average size per day, and
// bytes to KB, MB or GB with one decimal, by the reader's locale. The
// amounts are decimal strings that can exceed 2^53, so every step uses
// BigInt until the final formatting.

import type { MessageId } from "@whitespace/i18n";

const SECONDS_PER_DAY = 86400n;

/**
 * The average bytes stored over one day: byte-seconds divided by 86,400,
 * rounded down. The result is a `bigint` of whole bytes, ready for
 * `formatBytes`.
 */
export function averageBytes(byteSeconds: bigint): bigint {
  return byteSeconds / SECONDS_PER_DAY;
}

/** The thresholds and labels for each unit, largest first. */
const UNITS: readonly { threshold: bigint; divisor: bigint; unit: string }[] = [
  { threshold: 1_000_000_000n, divisor: 1_000_000_000n, unit: "GB" },
  { threshold: 1_000_000n, divisor: 1_000_000n, unit: "MB" },
  { threshold: 1_000n, divisor: 1_000n, unit: "KB" },
];

/**
 * Formats a `bigint` of whole units and a single-digit tenths as "1.2" in
 * the reader's locale: the whole part goes through `Intl.NumberFormat` as a
 * `bigint`, so grouping is exact at any size, and the tenth takes the
 * fraction's place. The same approach as `formatMoney` in `costs/format.ts`.
 */
function formatDecimal(locale: string, whole: bigint, tenths: bigint): string {
  const format = new Intl.NumberFormat(locale, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
  const placeholder = whole === 0n ? 0n : whole;
  return format
    .formatToParts(placeholder)
    .map((part) => {
      if (part.type === "fraction") return String(tenths);
      if (part.type === "integer" && whole === 0n) return "0";
      return part.value;
    })
    .join("");
}

/**
 * Whole bytes as "1.2 GB", "340.5 MB", "7.0 KB", with one decimal place
 * in the reader's locale. The decimal is the reader's: a comma in German.
 * An amount under 1,000 bytes returns `null`: the caller shows it through
 * the translation layer with a plural form.
 */
export function formatBytes(
  locale: string,
  bytes: bigint,
): { formatted: string; unit: null } | { formatted: null; unit: "bytes"; count: bigint } {
  for (const { threshold, divisor, unit } of UNITS) {
    if (bytes >= threshold) {
      const whole = bytes / divisor;
      const remainder = bytes % divisor;
      const tenths = (remainder * 10n) / divisor;
      return { formatted: `${formatDecimal(locale, whole, tenths)}\u00a0${unit}`, unit: null };
    }
  }
  return { formatted: null, unit: "bytes", count: bytes };
}

/**
 * The average bytes stored over several days: the sum of each day's
 * byte-seconds divided by 86,400 times the number of calendar days. Days
 * the hub left out between the first and last count as zero.
 */
export function averageOverDays(sumByteSeconds: bigint, calendarDays: number): bigint {
  if (calendarDays <= 0) return 0n;
  return sumByteSeconds / (SECONDS_PER_DAY * BigInt(calendarDays));
}

/**
 * The number of calendar days from `first` to `last` inclusive. Both are
 * `YYYY-MM-DD` strings. Returns 0 when `last` is before `first`.
 */
export function calendarDaysBetween(first: string, last: string): number {
  const a = Date.UTC(
    Number(first.slice(0, 4)),
    Number(first.slice(5, 7)) - 1,
    Number(first.slice(8, 10)),
  );
  const b = Date.UTC(
    Number(last.slice(0, 4)),
    Number(last.slice(5, 7)) - 1,
    Number(last.slice(8, 10)),
  );
  const diff = b - a;
  if (diff < 0) return 0;
  return Math.round(diff / 86_400_000) + 1;
}

/** The message id for bytes with a plural form. */
export const BYTES_MESSAGE: MessageId = "footprint.bytes";
