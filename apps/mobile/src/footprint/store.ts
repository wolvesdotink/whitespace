// The owner of the footprint's state: the usage days read so far, where the
// first page and the next one stand. Screens read its snapshot and call its
// methods; nothing else keeps a copy.

import type { components } from "@whitespace/api-client";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";

type Wire = components["schemas"]["UsagePage"];
type WireDay = components["schemas"]["UsageDay"];

const DAY = /^([0-9]{4})-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$/;
const AMOUNT = /^(?:0|[1-9][0-9]*)$/;

/** One finished UTC day's usage, with amounts as BigInt. */
export type UsageDay = {
  readonly day: string;
  readonly storedByteSeconds: bigint;
  readonly servedBytes: bigint;
  readonly transcodeMilliseconds: bigint;
};

export type FootprintSnapshot = {
  readonly first:
    | { readonly kind: "idle" | "loading" }
    | { readonly kind: "ready"; readonly empty: boolean }
    | { readonly kind: "error"; readonly problem: Problem };
  readonly days: readonly UsageDay[];
  readonly more:
    | { readonly kind: "end" }
    | { readonly kind: "idle" | "loading"; readonly before: string }
    | { readonly kind: "error"; readonly before: string; readonly problem: Problem };
};

const INITIAL: FootprintSnapshot = {
  first: { kind: "idle" },
  days: [],
  more: { kind: "end" },
};

/** A page of usage days, parsed from the hub's answer. */
export type UsagePage = {
  readonly days: readonly UsageDay[];
  readonly next: string | null;
};

/** Reads one page of usage from the hub, signed as the caller. */
export type UsageReader = (before: string | null) => Promise<Outcome<UsagePage>>;

/** A reader that calls `GET /costs/usage` through the account's signed API. */
export function usageReaderOf(api: AccountApi): UsageReader {
  return async (before) => {
    try {
      const answer = await api.readUsage(before);
      if (!answer.ok) return answer;
      return parseUsagePage(answer.value, before);
    } catch {
      return { ok: false, problem: { kind: "unexpected" } };
    }
  };
}

function parseUsagePage(wire: Wire, before: string | null): Outcome<UsagePage> {
  if (!Array.isArray(wire.days)) {
    return { ok: false, problem: { kind: "footprint_unreadable" } };
  }
  const next = wire.next_before ?? null;
  if (next !== null && !DAY.test(next)) {
    return { ok: false, problem: { kind: "footprint_unreadable" } };
  }
  const days: UsageDay[] = [];
  let above = before;
  for (const day of wire.days) {
    const parsed = parseDay(day);
    if (parsed === null) return { ok: false, problem: { kind: "footprint_unreadable" } };
    if (above !== null && parsed.day >= above) {
      return { ok: false, problem: { kind: "footprint_unreadable" } };
    }
    above = parsed.day;
    days.push(parsed);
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
  if (!DAY.test(wire.day)) return null;
  if (!AMOUNT.test(wire.stored_byte_seconds)) return null;
  if (!AMOUNT.test(wire.served_bytes)) return null;
  if (!AMOUNT.test(wire.transcode_milliseconds)) return null;
  return {
    day: wire.day,
    storedByteSeconds: BigInt(wire.stored_byte_seconds),
    servedBytes: BigInt(wire.served_bytes),
    transcodeMilliseconds: BigInt(wire.transcode_milliseconds),
  };
}

/** The footprint store: days read in pages, newest first. */
export class FootprintStore {
  #snapshot: FootprintSnapshot = INITIAL;
  readonly #listeners = new Set<() => void>();
  readonly #read: UsageReader;
  #walk = 0;

  constructor(read: UsageReader) {
    this.#read = read;
  }

  getSnapshot = (): FootprintSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(next: FootprintSnapshot): void {
    this.#snapshot = next;
    for (const listener of this.#listeners) listener();
  }

  async #page(before: string | null): Promise<Outcome<UsagePage>> {
    try {
      return await this.#read(before);
    } catch {
      return { ok: false, problem: { kind: "unexpected" } };
    }
  }

  load(): Promise<void> {
    return this.#snapshot.first.kind === "idle" ? this.#first() : Promise.resolve();
  }

  retry(): Promise<void> {
    return this.#snapshot.first.kind === "loading" ? Promise.resolve() : this.#first();
  }

  async #first(): Promise<void> {
    const walk = ++this.#walk;
    this.#set({ ...INITIAL, first: { kind: "loading" } });
    const answer = await this.#page(null);
    if (walk !== this.#walk) return;
    if (answer.ok) {
      const { days, next } = answer.value;
      this.#set({
        first: { kind: "ready", empty: days.length === 0 },
        days,
        more: next === null ? { kind: "end" } : { kind: "idle", before: next },
      });
    } else {
      this.#set({ ...INITIAL, first: { kind: "error", problem: answer.problem } });
    }
  }

  async loadMore(): Promise<void> {
    const { more } = this.#snapshot;
    if (more.kind !== "idle" && more.kind !== "error") return;
    const walk = this.#walk;
    const { before } = more;
    this.#set({ ...this.#snapshot, more: { kind: "loading", before } });
    const answer = await this.#page(before);
    const current = this.#snapshot;
    if (walk !== this.#walk) {
      if (current.more.kind === "loading") {
        this.#set({ ...current, more: { kind: "idle", before } });
      }
      return;
    }
    if (!answer.ok) {
      this.#set({ ...current, more: { kind: "error", before, problem: answer.problem } });
      return;
    }
    const { days, next } = answer.value;
    this.#set({
      ...current,
      days: [...current.days, ...days],
      more: next === null ? { kind: "end" } : { kind: "idle", before: next },
    });
  }
}
