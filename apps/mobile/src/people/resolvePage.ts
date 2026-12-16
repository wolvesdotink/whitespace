// Finds which account a page address names, and what to say when it names
// none. The hub answers a handle nobody has, a handle held after a change
// and the handle of a deleted account the same way (profiles README,
// "Decisions"), so only an address that also carries the account id can
// tell them apart.

import { checkHandle, normalizeHandle } from "../profile/rules";
import type { AccountApi, PublicProfile } from "../session/controller";
import { isAccountId } from "../session/controller";
import type { Problem } from "../session/problems";

export type PageTarget =
  | { readonly kind: "found"; readonly profile: PublicProfile }
  /** The handle is this account's own. */
  | { readonly kind: "own" }
  /** The account behind the link now has another handle. */
  | { readonly kind: "moved"; readonly profile: PublicProfile }
  /** The account behind the link was deleted. */
  | { readonly kind: "deleted" }
  /** No profile has this handle, and the app cannot tell more. */
  | { readonly kind: "missing"; readonly handle: string }
  | { readonly kind: "error"; readonly problem: Problem };

/** The handle as the hub stores it, from an address that may start with `@`. */
export function handleOf(value: string): string {
  return normalizeHandle(value.replace(/^@/, ""));
}

export async function resolvePage(
  api: AccountApi,
  rawHandle: string,
  rawAccount: string | undefined,
): Promise<PageTarget> {
  const handle = handleOf(rawHandle);
  const account = rawAccount !== undefined && isAccountId(rawAccount) ? rawAccount : null;
  if (checkHandle(handle) !== null) return { kind: "missing", handle };
  const read = await api.readProfileByHandle(handle);
  if (!read.ok) return { kind: "error", problem: read.problem };
  const profile = read.value;
  // A handle that names another account than the link did was given up and
  // taken again: the link meant the account, not the handle.
  if (profile !== null && (account === null || profile.account === account)) {
    return profile.account === api.account ? { kind: "own" } : { kind: "found", profile };
  }
  if (account === null) return { kind: "missing", handle };
  return whereAccountWent(api, account, handle);
}

async function whereAccountWent(
  api: AccountApi,
  account: string,
  handle: string,
): Promise<PageTarget> {
  const current = await api.readProfileOf(account);
  if (!current.ok) return { kind: "error", problem: current.problem };
  if (current.value !== null) return { kind: "moved", profile: current.value };
  const deleted = await api.readDeleted(account);
  if (!deleted.ok) return { kind: "error", problem: deleted.problem };
  return deleted.value ? { kind: "deleted" } : { kind: "missing", handle };
}
