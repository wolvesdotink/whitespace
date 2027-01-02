// The hours of the day as the hub holds them, in UTC, and as this device's
// clock shows them today.

/** Today at `hour` in UTC. */
const todayAt = (hour: number): Date => {
  const at = new Date(Date.now());
  at.setUTCHours(hour, 0, 0, 0);
  return at;
};

const minutesOf = (at: Date) => at.getHours() * 60 + at.getMinutes();

/** Each hour in UTC with a time of this device at which it begins, by that time of the day. */
export const hoursOfDay = (): { utc: number; at: Date }[] =>
  Array.from({ length: 24 }, (_, utc) => ({ utc, at: todayAt(utc) })).sort(
    (a, b) => minutesOf(a.at) - minutesOf(b.at),
  );

/** Whether `hour` lies in the hours from `from` to `to`, which can cross midnight. */
export const isWithin = (hour: number, { from, to }: { from: number; to: number }): boolean =>
  (hour - from + 24) % 24 < (to - from + 24) % 24;

/** The hour in UTC in which `hour` of this device's clock begins today. */
export function utcHourOf(hour: number): number {
  const at = new Date(Date.now());
  at.setHours(hour, 0, 0, 0);
  return at.getUTCHours();
}
