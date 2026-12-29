import { useRead, useReadOnReturn } from "../money/useRead";
import type { AccountApi } from "../session/controller";

/** Whether the account can come back by its address. `unknown` until that is read, and where it cannot be. */
export function useComesBack(api: AccountApi): "yes" | "no" | "unknown" {
  const [answer, again] = useRead(api.email.read);
  // The person can switch it on the page of the address and come back.
  useReadOnReturn(again);
  if (!answer?.ok) return "unknown";
  return answer.value?.address?.use === "way-back" ? "yes" : "no";
}
