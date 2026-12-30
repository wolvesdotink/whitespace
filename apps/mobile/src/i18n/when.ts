// When something was made, in the few words that a list has room for, with
// the whole date for a screen reader.

import type { IntlShape } from "react-intl";

export type When = {
  /** "Now", "12 min", "5 h", "Yesterday", "Monday", "Dec 12" or "Dec 12, 2025". */
  readonly text: string;
  /** The whole date with the time. */
  readonly spoken: string;
};

const MINUTE = 60;
const HOUR = 60 * MINUTE;

/** How many days lie between the days of two dates, by the clock of this device. */
function daysBetween(from: Date, to: Date): number {
  const day = (date: Date) => Date.UTC(date.getFullYear(), date.getMonth(), date.getDate());
  return Math.round((day(to) - day(from)) / 86_400_000);
}

/** The date and the time in full. */
export const fullDate = (seconds: number, intl: IntlShape): string =>
  intl.formatDate(new Date(seconds * 1000), { dateStyle: "long", timeStyle: "short" });

/** "Today", "Yesterday", a weekday of the last days, or a date, which says its year once that is another. */
export function dayOf(seconds: number, intl: IntlShape, now = Date.now()): string {
  const [date, today] = [new Date(seconds * 1000), new Date(now)];
  const days = daysBetween(date, today);
  // The hub's clock may be a little ahead, also over midnight.
  if (days <= 0) return intl.formatMessage({ id: "when.today" });
  if (days === 1) return intl.formatMessage({ id: "when.yesterday" });
  if (days > 1 && days < 7) return intl.formatDate(date, { weekday: "long" });
  const year = date.getFullYear() === today.getFullYear() ? {} : { year: "numeric" as const };
  return intl.formatDate(date, { month: "short", day: "numeric", ...year });
}

/**
 * How long ago it was while that says more than a date, for up to a day, and
 * then the day. A clock that is behind the hub's reads "Now".
 */
export function whenOf(seconds: number, intl: IntlShape, now = Date.now()): When {
  const spoken = fullDate(seconds, intl);
  const ago = now / 1000 - seconds;
  if (ago < MINUTE) return { text: intl.formatMessage({ id: "when.now" }), spoken };
  if (ago < HOUR) {
    const minutes = Math.floor(ago / MINUTE);
    return { text: intl.formatMessage({ id: "when.minutes" }, { minutes }), spoken };
  }
  if (ago < 24 * HOUR) {
    const hours = Math.floor(ago / HOUR);
    return { text: intl.formatMessage({ id: "when.hours" }, { hours }), spoken };
  }
  return { text: dayOf(seconds, intl, now), spoken };
}

/** The time of a day, such as "9:20 AM". */
export const timeOf = (seconds: number, intl: IntlShape): string =>
  intl.formatDate(new Date(seconds * 1000), { timeStyle: "short" });
