import { useMemo } from "react";
import type { AccountApi } from "../session/controller";
import type { ReceivingApi } from "./api";

/** The requests about the money that `organisation` gets, or without one the account. */
export function useReceiving(api: AccountApi, organisation: string | undefined): ReceivingApi {
  return useMemo(
    () => (organisation === undefined ? api.money : api.money.receivingOf(organisation)),
    [api, organisation],
  );
}
