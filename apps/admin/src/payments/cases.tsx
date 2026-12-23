// The one owner of the list while the Payments section is open, and of the
// payment left last, so the list can put focus back on its row.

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

export type Cases =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | {
      readonly kind: "ready";
      readonly rows: readonly Row[];
      /** Whether the hub can have more than it answered. */
      readonly full: boolean;
    };

interface CasesContext {
  readonly cases: Cases;
  /** Reads the list again, which shows as it was until the answer. `true` once it is new. */
  reload(): Promise<boolean>;
  readonly left: RefObject<string | null>;
}

const Context = createContext<CasesContext | null>(null);

export function useCases(): CasesContext {
  const cases = useContext(Context);
  if (cases === null) throw new Error("useCases needs a CasesProvider above it");
  return cases;
}

export function CasesProvider({ client, children }: { client: StaffClient; children: ReactNode }) {
  const { readMe } = useDevice();
  const [cases, setCases] = useState<Cases>({ kind: "loading" });
  const left = useRef<string | null>(null);
  // Counts the reads: the answer of an overtaken one is dropped.
  const reads = useRef(0);
  const reload = useCallback(async () => {
    reads.current += 1;
    const read = reads.current;
    const answer = await client.paymentCases();
    if (read !== reads.current) return false;
    if (answer.ok) {
      const { cases: found } = answer.data;
      setCases({ kind: "ready", rows: rowsOf(found), full: found.length >= MOST });
    } else {
      const refusal = refusalOf(answer.error);
      setCases({ kind: "refused", refusal });
      if (readsMeAgain(refusal)) void readMe();
    }
    return answer.ok;
  }, [client, readMe]);
  useEffect(() => {
    void reload();
    return () => {
      reads.current += 1;
    };
  }, [reload]);
  return <Context.Provider value={{ cases, reload, left }}>{children}</Context.Provider>;
}
