import { useRead, useReadOnReturn } from "../money/useRead";
import type { AccountApi } from "../session/controller";
import type { EmailState } from "./email";
import { countsAsWayIn, WAY_BACK_OFFERED } from "./offered";

/** While an address opens no way back, the page asks for none. */
const readNone = async () => ({ ok: true, value: null }) as const;

/** Whether the account can come back by its address. `unknown` until that is read, and where it cannot be. */
export function useComesBack(api: AccountApi): "yes" | "no" | "unknown" {
  const [answer, again] = useRead<EmailState | null>(WAY_BACK_OFFERED ? api.email.read : readNone);
  // The person can switch it on the page of the address and come back.
  useReadOnReturn(again);
  if (!answer?.ok) return "unknown";
  return countsAsWayIn(answer.value) ? "yes" : "no";
}
