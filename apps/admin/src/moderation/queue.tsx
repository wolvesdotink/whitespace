// The one owner of the queue while the Moderation section is open: the
// pages read so far, in the hub's order, and the case left last, so the
// queue can put focus back on its row. It holds what the queue route
// answers (ids, times, counts), never what a case holds. It reads the
// queue when the section opens and again only when asked, and drops the
// row of a case the case screen found closed, since the hub's queue lists
// open cases only.

import type { StaffClient } from "@whitespace/crypto";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { type Refusal, refusalOf } from "../staff/refusal";
import type { CaseList, CaseSummary } from "./words";

export type Queue =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | {
      readonly kind: "ready";
      readonly cases: readonly CaseSummary[];
      /** The cursor of the next page, or `null` after the last. */
      readonly next: string | null;
      /** What the last page said of the whole queue: how many cases are open, how many of them urgent, and the cursor after these. */
      readonly open: number;
      readonly urgent: number;
      readonly afterUrgent: string | null;
      /** Why the last read of the page after the urgent cases failed, or `null`. */
      readonly skipFailed: Refusal | null;
      /** The read of another page: under way, refused as the next page, or neither. */
      readonly more: "idle" | "loading" | Refusal;
    };

interface QueueContext {
  readonly queue: Queue;
  /** Reads the queue again from its first page. */
  reload(): void;
  /** Reads the next page and adds it. */
  more(): void;
  /** Reads the first page after the urgent cases and shows it in place of the rows; `true` once it did. */
  skipUrgent(): Promise<boolean>;
  /** Notes the case a moderator opened, for the focus on the way back. */
  leave(caseId: string): void;
  /** The case noted by `leave`, once: the queue takes it when it appears. */
  takeLeft(): string | null;
  /** Drops the row of a case that is closed. */
  drop(caseId: string): void;
}

const Context = createContext<QueueContext | null>(null);

export function useQueue(): QueueContext {
  const queue = useContext(Context);
  if (queue === null) throw new Error("useQueue needs a QueueProvider above it");
  return queue;
}

/** The queue after the page `list`, whose rows follow `kept`. */
function ready(kept: readonly CaseSummary[], list: CaseList): Queue {
  return {
    kind: "ready",
    cases: [...kept, ...list.cases],
    next: list.next_cursor ?? null,
    open: list.open_count,
    urgent: list.urgent_count,
    afterUrgent: list.after_urgent ?? null,
    skipFailed: null,
    more: "idle",
  };
}

export function QueueProvider({ client, children }: { client: StaffClient; children: ReactNode }) {
  const [queue, setQueue] = useState<Queue>({ kind: "loading" });
  const left = useRef<string | null>(null);
  // Counts the reads from the first page. A page read under an earlier
  // count is dropped when its answer arrives.
  const reads = useRef(0);

  const reload = useCallback(() => {
    reads.current += 1;
    const read = reads.current;
    setQueue({ kind: "loading" });
    void client.cases().then((answer) => {
      if (read !== reads.current) return;
      setQueue(
        answer.ok ? ready([], answer.data) : { kind: "refused", refusal: refusalOf(answer.error) },
      );
    });
  }, [client]);

  /** Reads the next page and adds it, or the first one after the urgent cases and shows it alone. */
  const page = async (cursor: "next" | "afterUrgent"): Promise<boolean> => {
    if (queue.kind !== "ready" || queue[cursor] === null || queue.more === "loading") return false;
    const read = reads.current;
    const kept = cursor === "next" ? queue.cases : [];
    setQueue({ ...queue, more: "loading" });
    const answer = await client.cases(queue[cursor]);
    if (read !== reads.current) return false;
    if (answer.ok) setQueue(ready(kept, answer.data));
    else {
      const refusal = refusalOf(answer.error);
      setQueue({ ...queue, [cursor === "next" ? "more" : "skipFailed"]: refusal });
    }
    return answer.ok;
  };
  const more = () => void page("next");
  const skipUrgent = () => page("afterUrgent");

  const leave = useCallback((caseId: string) => {
    left.current = caseId;
  }, []);
  const takeLeft = useCallback(() => {
    const caseId = left.current;
    left.current = null;
    return caseId;
  }, []);

  const drop = useCallback((caseId: string) => {
    setQueue((shown) =>
      shown.kind === "ready"
        ? { ...shown, cases: shown.cases.filter((summary) => summary.case_id !== caseId) }
        : shown,
    );
  }, []);

  useEffect(reload, [reload]);

  return (
    <Context.Provider value={{ queue, reload, more, skipUrgent, leave, takeLeft, drop }}>
      {children}
    </Context.Provider>
  );
}
