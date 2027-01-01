// Electricity in words people can picture: an LED lamp of 5 watts. The ranges
// are the operator's, see docs/decisions/0019-electricity.md.

import type { IntlShape } from "react-intl";
import type { Range } from "./months";

/** What the lamp of the comparison takes, in watts. */
const LAMP_WATTS = 5;

const times = ({ low, high }: Range, factor: number): Range => ({
  low: low * factor,
  high: high * factor,
});

/**
 * What keeping `byteSeconds` over `days` days takes in a month of 30 such
 * days, in watt-hours, at `tbMonth` watt-hours for 10^12 bytes a month. A
 * double holds the bytes well enough: two digits of the result are shown.
 */
export function monthlyWattHours(byteSeconds: bigint, days: number, tbMonth: Range): Range {
  return times(tbMonth, Number(byteSeconds) / (86_400 * days) / 1e12);
}

/** What `watts` take in 30 days, in watt-hours. */
export const inThirtyDays = (watts: Range): Range => times(watts, 30 * 24);

/** How many of the lamps take as much as `watts`. */
export const lamps = (watts: Range): Range => times(watts, 1 / LAMP_WATTS);

/** A number with two digits that count: a range this wide gives no more away. */
function rounded(amount: number): number {
  return Number(amount.toPrecision(2));
}

/** `low` to `high`, or one of them where both read the same. */
const between = (intl: IntlShape, low: string, high: string): string =>
  low === high ? high : intl.formatMessage({ id: "electricity.range" }, { low, high });

/** `range` in the reader's language, such as "5 to 40". */
export function formatRange(intl: IntlShape, range: Range): string {
  const text = (amount: number) => intl.formatNumber(amount, { maximumSignificantDigits: 2 });
  return between(intl, text(range.low), text(range.high));
}

/** Watt-hours as "3.4 to 34 Wh", or in kWh once the most is a thousand. */
export function formatWattHours(intl: IntlShape, wattHours: Range): string {
  const kilo = rounded(wattHours.high) >= 1000;
  return intl.formatMessage(
    { id: kilo ? "electricity.kilowattHours" : "electricity.wattHours" },
    { range: formatRange(intl, kilo ? times(wattHours, 1 / 1000) : wattHours) },
  );
}

/** How long the lamp shines on `wattHours`, such as "41 minutes to 6.8 hours" or "1 to 10 hours". */
export function formatLampTime(intl: IntlShape, wattHours: Range): string {
  const time = (exact: number) => {
    const minutes = Math.max(1, Math.round(exact * 60));
    if (minutes < 60) {
      const text = intl.formatMessage({ id: "electricity.minutes" }, { minutes });
      return { unit: "minutes", amount: minutes, text };
    }
    const hours = Math.max(1, rounded(exact));
    const text = intl.formatMessage({ id: "electricity.hours" }, { hours });
    return { unit: "hours", amount: hours, text };
  };
  const range = lamps(wattHours);
  const [low, high] = [time(range.low), time(range.high)];
  if (low.text === high.text) return high.text;
  const from = low.unit === high.unit ? intl.formatNumber(low.amount) : low.text;
  return between(intl, from, high.text);
}
