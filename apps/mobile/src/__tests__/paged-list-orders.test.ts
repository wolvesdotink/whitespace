// Every order of `load`, `loadMore` and `refresh` on one list, with at most
// two reads in flight, each answered in either order with a page or a
// failure. Whatever the order, the list never claims a read that does not
// run, never shows an item twice, and every failure offers a way on.

import type { Outcome } from "../session/controller";
import { type Page, PagedList } from "../state/pagedList";
import { deferred } from "../testing/memoryApi";

type Item = { readonly id: string };
type Answer = Outcome<Page<Item>>;

/** The hub's pages: each overlaps the next by one item, as when a post moves pages. */
const PAGES: Record<string, Page<Item>> = {
  first: { items: [{ id: "p1" }, { id: "p2" }], nextCursor: "2" },
  "2": { items: [{ id: "p2" }, { id: "p3" }], nextCursor: "3" },
  "3": { items: [{ id: "p3" }, { id: "p4" }], nextCursor: null },
};

type Step =
  | { readonly kind: "call"; readonly method: "load" | "loadMore" | "refresh" }
  | { readonly kind: "answer"; readonly read: number; readonly ok: boolean };

const STARTS = 4;
const IN_FLIGHT = 2;

type Run = {
  readonly list: PagedList<Item>;
  /** Reads not answered yet, in the order they began. */
  readonly pending: { readonly cursor: string | null; resolve: (answer: Answer) => void }[];
  starts: number;
};

function start(): Run {
  const pending: Run["pending"] = [];
  const list = new PagedList<Item>((cursor) => {
    const read = deferred<Answer>();
    pending.push({ cursor, resolve: read.resolve });
    return read.promise;
  });
  return { list, pending, starts: 0 };
}

async function flush() {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
}

async function apply(run: Run, step: Step): Promise<void> {
  if (step.kind === "call") {
    run.starts += 1;
    void run.list[step.method]();
  } else {
    const [read] = run.pending.splice(step.read, 1);
    if (read === undefined) throw new Error("no such read");
    const page = PAGES[read.cursor ?? "first"];
    if (page === undefined) throw new Error(`no page for ${String(read.cursor)}`);
    read.resolve(step.ok ? { ok: true, value: page } : { ok: false, problem: { kind: "server" } });
  }
  await flush();
}

/** What the list claims about reads, against the reads that run. */
function checkRunning(run: Run, path: readonly Step[]): void {
  const { first, more, refreshing } = run.list.getSnapshot();
  const where = JSON.stringify(path);
  if (run.pending.length === 0) {
    expect({ where, first: first.kind }).not.toEqual({ where, first: "loading" });
    expect({ where, more: more.kind }).not.toEqual({ where, more: "loading" });
    expect({ where, refreshing }).toEqual({ where, refreshing: false });
  }
  if (more.kind === "loading") {
    // A read of a next page runs.
    expect({ where, reading: run.pending.some((read) => read.cursor !== null) }).toEqual({
      where,
      reading: true,
    });
  }
  const ids = run.list.getSnapshot().items.map((item) => item.id);
  expect({ where, ids }).toEqual({ where, ids: [...new Set(ids)] });
}

/** Every path of steps from an empty list until every read is answered. */
function paths(): Step[][] {
  const out: Step[][] = [];
  // A path is explored by its counts alone; the list decides which calls read.
  const walk = (path: Step[], starts: number, inFlight: number) => {
    const next: Step[] = [];
    if (starts < STARTS && inFlight < IN_FLIGHT) {
      for (const method of ["load", "loadMore", "refresh"] as const) {
        next.push({ kind: "call", method });
      }
    }
    for (let read = 0; read < inFlight; read += 1) {
      next.push({ kind: "answer", read, ok: true }, { kind: "answer", read, ok: false });
    }
    if (next.length === 0) {
      out.push(path);
      return;
    }
    for (const step of next) {
      if (step.kind === "call") walk([...path, step], starts + 1, inFlight + 1);
      else walk([...path, step], starts, inFlight - 1);
    }
  };
  walk([], 0, 0);
  return out;
}

it("never shows loading without a read, nor an item twice, and offers a way on after each failure", async () => {
  let ended = 0;
  for (const path of paths()) {
    const run = start();
    const taken: Step[] = [];
    let valid = true;
    for (const step of path) {
      // A call that reads nothing leaves one read fewer to answer: the
      // path's later answers then name reads that do not exist.
      if (step.kind === "answer" && step.read >= run.pending.length) {
        valid = false;
        break;
      }
      const before = run.pending.length;
      await apply(run, step);
      taken.push(step);
      checkRunning(run, taken);
      if (step.kind === "call" && run.pending.length === before) {
        // The call read nothing; the path is covered by the one without it.
        valid = false;
        break;
      }
    }
    if (!valid || run.pending.length > 0) continue;
    ended += 1;
    const { first, more } = run.list.getSnapshot();
    const where = JSON.stringify(taken);
    if (first.kind === "error") {
      void run.list.retry();
      expect({ where, reads: run.pending.length }).toEqual({ where, reads: 1 });
    } else if (more.kind === "error") {
      void run.list.loadMore();
      expect({ where, reads: run.pending.map((read) => read.cursor) }).toEqual({
        where,
        reads: [more.cursor],
      });
    }
  }
  // Guards against a harness that skips everything.
  expect(ended).toBeGreaterThan(100);
});
