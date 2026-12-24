// The owner of the cost page's state: it reads only when asked, pages as
// the hub pages, and drops what a newer read replaced.

import type { CostPage } from "../costs/months";
import { CostStore } from "../costs/store";
import type { Outcome } from "../session/controller";

/** A reader whose answers the test hands out one at a time. */
function heldReader() {
  const calls: {
    before: string | null;
    fresh: boolean;
    answer: (page: Outcome<CostPage>) => void;
  }[] = [];
  const read = (before: string | null, fresh = false) =>
    new Promise<Outcome<CostPage>>((resolve) => calls.push({ before, fresh, answer: resolve }));
  return { read, calls };
}

const month = (id: string) => {
  const [year = 0, number = 0] = id.split("-").map(Number);
  const eur = { minor: 100n, currency: "EUR", digits: 2 };
  return {
    id,
    month: { year, month: number },
    cost: eur,
    categories: [{ category: "other" as const, amount: eur }],
    entered: [],
    lastEnteredOn: { year, month: number, day: 1 },
    accounts: null,
    payments: null,
  };
};

const ok = (ids: string[], next: string | null = null): Outcome<CostPage> => ({
  ok: true,
  value: {
    ledger: "open",
    months: ids.map(month),
    next,
    commission: null,
    hosting: null,
    prices: null,
  },
});

const flush = () => new Promise((resolve) => setImmediate(resolve));

describe("the cost store", () => {
  it("reads the newest page once, however often the page asks", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    void store.load();
    expect(calls.map((call) => call.before)).toEqual([null]);
    calls[0]?.answer(ok(["2026-11", "2026-10"], "2026-10"));
    await flush();
    void store.load();
    expect(calls).toHaveLength(1);
    expect(store.getSnapshot()).toMatchObject({
      first: { kind: "ready", ledger: "open" },
      more: { kind: "idle", before: "2026-10" },
    });
    expect(store.getSnapshot().months.map((m) => m.id)).toEqual(["2026-11", "2026-10"]);
  });

  it("pages with the month the hub named, once at a time, to the last page", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.loadMore();
    void store.loadMore();
    expect(calls.map((call) => call.before)).toEqual([null, "2026-11"]);
    expect(store.getSnapshot().more).toEqual({ kind: "loading", before: "2026-11" });
    calls[1]?.answer(ok(["2026-08"]));
    await flush();
    expect(store.getSnapshot().months.map((m) => m.id)).toEqual(["2026-11", "2026-08"]);
    expect(store.getSnapshot().more).toEqual({ kind: "end" });
    void store.loadMore();
    expect(calls).toHaveLength(2);
  });

  it("tells an empty ledger apart from one whose months are not over", async () => {
    const empty = new CostStore(async () => ({
      ok: true,
      value: {
        ledger: "empty",
        months: [],
        next: null,
        commission: null,
        hosting: null,
        prices: null,
      },
    }));
    await empty.load();
    expect(empty.getSnapshot().first).toEqual({ kind: "ready", ledger: "empty" });
    const open = new CostStore(async () => ok([]));
    await open.load();
    expect(open.getSnapshot().first).toEqual({ kind: "ready", ledger: "open" });
  });

  it("says why the first page failed, and reads it again on retry", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer({ ok: false, problem: { kind: "unreachable" } });
    await flush();
    expect(store.getSnapshot().first).toEqual({
      kind: "error",
      problem: { kind: "unreachable" },
    });
    // A failed page is not read again by itself.
    void store.load();
    expect(calls).toHaveLength(1);
    void store.retry();
    void store.retry();
    expect(store.getSnapshot().first).toEqual({ kind: "loading" });
    expect(calls).toHaveLength(2);
    calls[1]?.answer(ok(["2026-11"]));
    await flush();
    expect(store.getSnapshot().first).toEqual({ kind: "ready", ledger: "open" });
  });

  it("gives a reader that throws a problem, so nothing stays loading", async () => {
    const store = new CostStore(async () => {
      throw new Error("broken");
    });
    await store.load();
    expect(store.getSnapshot().first).toEqual({ kind: "error", problem: { kind: "unexpected" } });
  });

  it("keeps the months when the next page fails, and tries that page again", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.loadMore();
    calls[1]?.answer({ ok: false, problem: { kind: "rate_limited", retryAt: 100 } });
    await flush();
    expect(store.getSnapshot().months.map((m) => m.id)).toEqual(["2026-11"]);
    expect(store.getSnapshot().more).toEqual({
      kind: "error",
      before: "2026-11",
      problem: { kind: "rate_limited", retryAt: 100 },
    });
    void store.loadMore();
    expect(calls[2]?.before).toBe("2026-11");
  });

  it("asks the hub itself on a refresh, while the first read and the next page may take a cache's copy", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.loadMore();
    calls[1]?.answer(ok(["2026-10"]));
    await flush();
    void store.refresh();
    expect(calls.map(({ before, fresh }) => [before, fresh])).toEqual([
      [null, false],
      ["2026-11", false],
      [null, true],
    ]);
  });

  it("keeps the months on screen while a refresh runs and after it failed", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.refresh();
    expect(store.getSnapshot().refreshing).toBe(true);
    expect(store.getSnapshot().months).toHaveLength(1);
    // The next page waits for the refresh, which names its own.
    void store.loadMore();
    expect(calls).toHaveLength(2);
    calls[1]?.answer({ ok: false, problem: { kind: "server" } });
    await flush();
    expect(store.getSnapshot()).toMatchObject({
      first: { kind: "error", problem: { kind: "server" } },
      refreshing: false,
      more: { kind: "idle", before: "2026-11" },
    });
    expect(store.getSnapshot().months).toHaveLength(1);
  });

  it("drops the answers of reads that a refresh replaced", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.loadMore();
    void store.refresh();
    // The next page and the refresh run; the refresh answers first.
    calls[2]?.answer(ok(["2026-12", "2026-11"], "2026-11"));
    await flush();
    calls[1]?.answer(ok(["2026-08"]));
    await flush();
    expect(store.getSnapshot().months.map((m) => m.id)).toEqual(["2026-12", "2026-11"]);
    expect(store.getSnapshot().more).toEqual({ kind: "idle", before: "2026-11" });
  });

  it("hands the next page back when a refresh began while it was read", async () => {
    const { read, calls } = heldReader();
    const store = new CostStore(read);
    void store.load();
    calls[0]?.answer(ok(["2026-11"], "2026-11"));
    await flush();
    void store.loadMore();
    void store.refresh();
    calls[1]?.answer(ok(["2026-08"]));
    await flush();
    // The page's answer is dropped, and the next page waits as before.
    expect(store.getSnapshot().months.map((m) => m.id)).toEqual(["2026-11"]);
    expect(store.getSnapshot().more).toEqual({ kind: "idle", before: "2026-11" });
  });
});
