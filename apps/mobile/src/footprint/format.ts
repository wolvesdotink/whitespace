// Byte amounts for people: byte-seconds to an average size per day, and
// bytes to KB, MB or GB with one decimal, by the reader's locale. The
// amounts are decimal strings that can exceed 2^53, so every step uses
// BigInt until the final division to one decimal place.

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
 * Whole bytes as "1.2 GB", "340.5 MB", "7.0 KB" or "0 bytes", with one
 * decimal place in the reader's locale. The decimal is the reader's: a
 * comma in German.
 */
export function formatBytes(locale: string, bytes: bigint): string {
  if (bytes === 0n) return formatZero(locale);
  for (const { threshold, divisor, unit } of UNITS) {
    if (bytes >= threshold) {
      const whole = bytes / divisor;
      const remainder = bytes % divisor;
      const tenths = (remainder * 10n) / divisor;
      const decimal = new Intl.NumberFormat(locale, {
        minimumFractionDigits: 1,
        maximumFractionDigits: 1,
      }).format(Number(whole) + Number(tenths) / 10);
      return `${decimal}\u00a0${unit}`;
    }
  }
  return formatSmall(locale, bytes);
}

function formatZero(locale: string): string {
  return `${new Intl.NumberFormat(locale).format(0)}\u00a0bytes`;
}

function formatSmall(locale: string, bytes: bigint): string {
  return `${new Intl.NumberFormat(locale).format(Number(bytes))}\u00a0bytes`;
}

/**
 * The average bytes stored over several days: the sum of each day's average
 * divided by the number of calendar days from `firstDay` to `lastDay`
 * inclusive. Days the hub left out between the first and last count as zero,
 * because no metered usage means no storage on those days.
 */
export function averageOverDays(sumOfAverages: bigint, calendarDays: number): bigint {
  if (calendarDays <= 0) return 0n;
  return sumOfAverages / BigInt(calendarDays);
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

/**
 * Transcoding time as minutes and seconds: "2 min 30 s", or "45 s" under a
 * minute, or "0 s" for zero.
 */
export function formatTranscoding(ms: bigint): string {
  const totalSeconds = Number(ms / 1000n);
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  if (minutes > 0) return `${minutes}\u00a0min ${seconds}\u00a0s`;
  return `${seconds}\u00a0s`;
}
