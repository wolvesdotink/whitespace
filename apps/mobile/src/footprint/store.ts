// The hub's usage page, checked and parsed. The screen keeps its own state;
// nothing here outlives it.

import type { components } from "@whitespace/api-client";
import { type CalendarDay, dayOf } from "../costs/months";
import type { AccountApi, Outcome } from "../session/controller";
import type { Page, PageReader } from "../state/pagedList";

type Wire = components["schemas"]["UsagePage"];

const AMOUNT = /^(?:0|[1-9][0-9]*)$/;

/** One finished UTC day's usage. */
export type UsageDay = {
  /** The day as the hub wrote it, `YYYY-MM-DD`: the list's key and the `before` of a page. */
  readonly id: string;
  readonly day: CalendarDay;
  readonly storedByteSeconds: bigint;
  readonly servedBytes: bigint;
};

/** Reads the usage of the account, or of `organisation`, in pages. */
export function usageReader(
  api: Pick<AccountApi, "readUsage">,
  organisation?: string,
): PageReader<UsageDay> {
  return async (before) => {
    const answer = await api.readUsage(before, organisation);
    return answer.ok ? parseUsagePage(answer.value, before) : answer;
  };
}

/**
 * Checks the hub's answer to a read with `before` and turns it into a page,
 * or into `footprint_unreadable` when any part of it is not what the API
 * describes: the screen then says that this version cannot read it, rather
 * than show a wrong number. The days fall strictly from `before`, and
 * `next_before` is the last day of the page.
 */
export function parseUsagePage(wire: Wire, before: string | null): Outcome<Page<UsageDay>> {
  const unreadable = { ok: false, problem: { kind: "footprint_unreadable" } } as const;
  // The types describe the API; the checks hold for any JSON.
  if (typeof wire !== "object" || wire === null || !Array.isArray(wire.days)) return unreadable;
  const items: UsageDay[] = [];
  let above = before;
  for (const raw of wire.days) {
    const day = parseDay(raw);
    if (day === null || (above !== null && day.id >= above)) return unreadable;
    above = day.id;
    items.push(day);
  }
  const nextCursor = wire.next_before ?? null;
  if (nextCursor !== null && nextCursor !== items.at(-1)?.id) return unreadable;
  return { ok: true, value: { items, nextCursor } };
}

function parseDay(wire: Wire["days"][number]): UsageDay | null {
  if (typeof wire !== "object" || wire === null) return null;
  const amounts = [wire.stored_byte_seconds, wire.served_bytes];
  if (!amounts.every((amount) => typeof amount === "string" && AMOUNT.test(amount))) return null;
  if (typeof wire.transcode_milliseconds !== "string") return null;
  const day = typeof wire.day === "string" ? dayOf(wire.day) : null;
  if (day === null) return null;
  return {
    id: wire.day,
    day,
    storedByteSeconds: BigInt(wire.stored_byte_seconds),
    servedBytes: BigInt(wire.served_bytes),
  };
}
