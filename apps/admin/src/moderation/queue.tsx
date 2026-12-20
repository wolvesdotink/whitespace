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
import type { CaseSummary } from "./words";

export type Queue =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | {
      readonly kind: "ready";
      readonly cases: readonly CaseSummary[];
      /** The cursor of the next page, or `null` after the last. */
      readonly next: string | null;
      /** The read of the next page: under way, refused, or neither. */
      readonly more: "idle" | "loading" | Refusal;
    };

interface QueueContext {
  readonly queue: Queue;
  /** Reads the queue again from its first page. */
  reload(): void;
  /** Reads the next page and adds it. */
  more(): void;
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
        answer.ok
          ? {
              kind: "ready",
              cases: answer.data.cases,
              next: answer.data.next_cursor ?? null,
              more: "idle",
            }
          : { kind: "refused", refusal: refusalOf(answer.error) },
      );
    });
  }, [client]);

  const more = useCallback(() => {
    if (queue.kind !== "ready" || queue.next === null || queue.more === "loading") return;
    const read = reads.current;
    const { cases, next } = queue;
    setQueue({ ...queue, more: "loading" });
    void client.cases(next).then((answer) => {
      if (read !== reads.current) return;
      setQueue(
        answer.ok
          ? {
              kind: "ready",
              cases: [...cases, ...answer.data.cases],
              next: answer.data.next_cursor ?? null,
              more: "idle",
            }
          : { kind: "ready", cases, next, more: refusalOf(answer.error) },
      );
    });
  }, [client, queue]);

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
    <Context.Provider value={{ queue, reload, more, leave, takeLeft, drop }}>
      {children}
    </Context.Provider>
  );
}
