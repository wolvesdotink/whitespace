import type { Href } from "expo-router";

/**
 * The page of the account with `handle`. `account`, when the app knows it,
 * lets the page tell a handle that changed or an account that was deleted
 * from a handle nobody has.
 */
export function pageHref(handle: string, account?: string): Href {
  return {
    pathname: "/u/[handle]",
    params: { handle, ...(account !== undefined && { account }) },
  };
}
