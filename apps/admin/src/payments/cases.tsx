// The one owner of the two lists while the Payments section is open, and of the
// payment or objection left last, so a list can put focus back on its row.

import type { ApiFailure, components } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import {
  createContext,
  type ReactNode,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { useDevice } from "../device/DeviceProvider";
import { type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { type Row, rowsOf } from "./words";

/** The most rows the hub answers. */
const MOST = 100;

interface Rows<R> {
  readonly rows: readonly R[];
  /** Whether the hub can have more than it answered. */
  readonly full: boolean;
}

export type List<R> =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | ({ readonly kind: "ready" } & Rows<R>);

type ObjectionRow = components["schemas"]["CollaborationObjectionSummary"];

interface CasesContext {
  readonly cases: List<Row>;
  readonly objections: List<ObjectionRow>;
  /** Reads both lists again, which show as they were until the answers. `true` once both are new. */
  reload(): Promise<boolean>;
  readonly left: RefObject<string | null>;
}

const Context = createContext<CasesContext | null>(null);

export function useCases(): CasesContext {
  const cases = useContext(Context);
  if (cases === null) throw new Error("useCases needs a CasesProvider above it");
  return cases;
}

/** What `read` answers, read once and again with each call of the function beside it. */
function useList<R>(
  read: () => Promise<{ readonly ok: true; readonly data: Rows<R> } | ApiFailure>,
) {
  const { readMe } = useDevice();
  const [list, setList] = useState<List<R>>({ kind: "loading" });
  // Counts the reads: the answer of an overtaken one is dropped.
  const reads = useRef(0);
  const reload = useCallback(async () => {
    reads.current += 1;
    const own = reads.current;
    const answer = await read();
    if (own !== reads.current) return false;
    if (answer.ok) {
      setList({ kind: "ready", ...answer.data });
    } else {
      const refusal = refusalOf(answer.error);
      setList({ kind: "refused", refusal });
      if (readsMeAgain(refusal)) void readMe();
    }
    return answer.ok;
  }, [read, readMe]);
  useEffect(() => {
    void reload();
    return () => {
      reads.current += 1;
    };
  }, [reload]);
  return [list, reload] as const;
}

export function CasesProvider({ client, children }: { client: StaffClient; children: ReactNode }) {
  const left = useRef<string | null>(null);
  const [cases, readCases] = useList(
    useCallback(async () => {
      const answer = await client.paymentCases();
      if (!answer.ok) return answer;
      const { cases: found } = answer.data;
      return { ok: true, data: { rows: rowsOf(found), full: found.length >= MOST } };
    }, [client]),
  );
  const [objections, readObjections] = useList(
    useCallback(async () => {
      const answer = await client.objections();
      if (!answer.ok) return answer;
      const { objections: rows } = answer.data;
      return { ok: true, data: { rows, full: rows.length >= MOST } };
    }, [client]),
  );
  const reload = useCallback(async () => {
    const read = await Promise.all([readCases(), readObjections()]);
    return read.every(Boolean);
  }, [readCases, readObjections]);
  return (
    <Context.Provider value={{ cases, objections, reload, left }}>{children}</Context.Provider>
  );
}
