import { Fragment, type ReactNode } from "react";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { useAccountApi } from "../session/SessionProvider";
import { AccountNeeded } from "./AccountNeeded";

/** A page of the signed-in account, made anew when another account takes its place. */
export function ForAccount({ children }: { children: (api: AccountApi) => ReactNode }) {
  const api = useAccountApi();
  const leave = useLeave();
  if (api === null) return <AccountNeeded icon="users" leave={leave} />;
  return <Fragment key={api.account}>{children(api)}</Fragment>;
}
