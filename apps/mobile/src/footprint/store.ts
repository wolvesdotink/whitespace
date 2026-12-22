// The parser and types of the footprint's usage page. The screen keeps its
// own state; nothing here outlives it.

import type { components } from "@whitespace/api-client";
import { dayOf } from "../costs/months";
import type { Outcome } from "../session/controller";

type Wire = components["schemas"]["UsagePage"];
type WireDay = components["schemas"]["UsageDay"];

const AMOUNT = /^(?:0|[1-9][0-9]*)$/;

/** One finished UTC day's usage, with amounts as BigInt. */
export type UsageDay = {
  readonly id: string;
  readonly day: string;
  readonly storedByteSeconds: bigint;
  readonly servedBytes: bigint;
};

/** A page of usage days, parsed from the hub's answer. */
export type UsagePage = {
  readonly days: readonly UsageDay[];
  readonly next: string | null;
};

/**
 * Checks the hub's JSON and turns it into a page, or `footprint_unreadable`
 * when any part of it is not what the API describes: the screen then says
 * that this version cannot read it, rather than show a wrong number. Each
 * value's type is checked, `dayOf` refuses a day the calendar does not hold,
 * and `next_before` must be the last day of the page.
 */
export function parseUsagePage(wire: Wire, before: string | null): Outcome<UsagePage> {
  if (typeof wire !== "object" || wire === null || !Array.isArray(wire.days)) {
    return { ok: false, problem: { kind: "footprint_unreadable" } };
  }
  const next =
    wire.next_before === undefined || wire.next_before === null ? null : wire.next_before;
  if (next !== null) {
    if (typeof next !== "string" || dayOf(next) === null) {
      return { ok: false, problem: { kind: "footprint_unreadable" } };
    }
  }
  if (wire.days.length === 0 && next !== null) {
    return { ok: false, problem: { kind: "footprint_unreadable" } };
  }
  const days: UsageDay[] = [];
  let above = before;
  for (const raw of wire.days) {
    const day = parseDay(raw);
    if (day === null) return { ok: false, problem: { kind: "footprint_unreadable" } };
    if (above !== null && day.day >= above) {
      return { ok: false, problem: { kind: "footprint_unreadable" } };
    }
    above = day.day;
    days.push(day);
  }
  if (next !== null && days.length > 0) {
    const last = days[days.length - 1];
    if (last !== undefined && next !== last.day) {
      return { ok: false, problem: { kind: "footprint_unreadable" } };
    }
  }
  return { ok: true, value: { days, next } };
}

function parseDay(wire: WireDay): UsageDay | null {
  if (typeof wire !== "object" || wire === null) return null;
  if (typeof wire.day !== "string" || dayOf(wire.day) === null) return null;
  if (typeof wire.stored_byte_seconds !== "string" || !AMOUNT.test(wire.stored_byte_seconds))
    return null;
  if (typeof wire.served_bytes !== "string" || !AMOUNT.test(wire.served_bytes)) return null;
  if (typeof wire.transcode_milliseconds !== "string") return null;
  return {
    id: wire.day,
    day: wire.day,
    storedByteSeconds: BigInt(wire.stored_byte_seconds),
    servedBytes: BigInt(wire.served_bytes),
  };
}
