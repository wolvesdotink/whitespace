// Finds which account a page address names, and what to say when it names
// none. The handle decides: a handle that has a profile shows that profile,
// whatever account id the address carries, since anyone can put any id in
// a link. The hub answers a handle nobody has, a handle held after a change
// and the handle of a deleted account the same way (profiles README,
// "Decisions"). After such an answer the page says what it knows of the
// account the address names, never that it had the handle: whoever made
// the link chose that id.

import { checkHandle, normalizeHandle } from "../profile/rules";
import type { AccountApi, Outcome, PublicProfile, ReaderApi } from "../session/controller";
import { isAccountId } from "../session/controller";
import type { PageKind, Problem } from "../session/problems";

export type PageTarget =
  | { readonly kind: "found"; readonly profile: PublicProfile }
  /** The handle is this account's own. */
  | { readonly kind: "own" }
  /** No profile has `handle`, and the account the link names has the profile `linked`. */
  | { readonly kind: "linked"; readonly handle: string; readonly linked: PublicProfile }
  /** No profile has `handle`, and the account the link names was deleted. */
  | { readonly kind: "linkedDeleted"; readonly handle: string }
  /** No profile has this handle, and the app cannot tell more. */
  | { readonly kind: "missing"; readonly handle: string }
  | { readonly kind: "error"; readonly problem: Problem };

/** The handle as the hub stores it, from an address that may start with `@`. */
export function handleOf(value: string): string {
  return normalizeHandle(value.trim().replace(/^@/, ""));
}

/** The profile with the handle a person typed in a form of a page of this `kind`. */
export async function profileByHandle(
  api: AccountApi,
  typed: string,
  kind: PageKind,
): Promise<Outcome<PublicProfile>> {
  const handle = handleOf(typed);
  const found =
    checkHandle(handle) === null
      ? await api.readProfileByHandle(handle)
      : ({ ok: true, value: null } as const);
  if (!found.ok) return found;
  return found.value === null
    ? { ok: false, problem: { kind, code: "unknown_handle" } }
    : { ok: true, value: found.value };
}

export async function resolvePage(
  api: ReaderApi,
  rawHandle: string,
  rawAccount: string | undefined,
): Promise<PageTarget> {
  const handle = handleOf(rawHandle);
  const account = rawAccount !== undefined && isAccountId(rawAccount) ? rawAccount : null;
  if (checkHandle(handle) !== null) return { kind: "missing", handle };
  const read = await api.readProfileByHandle(handle);
  if (!read.ok) return { kind: "error", problem: read.problem };
  const profile = read.value;
  if (profile !== null) {
    return profile.account === api.account ? { kind: "own" } : { kind: "found", profile };
  }
  if (account === null) return { kind: "missing", handle };
  return linkedAccount(api, account, handle);
}

async function linkedAccount(api: ReaderApi, account: string, handle: string): Promise<PageTarget> {
  const current = await api.readProfileOf(account);
  if (!current.ok) return { kind: "error", problem: current.problem };
  if (current.value !== null) return { kind: "linked", handle, linked: current.value };
  const deleted = await api.readDeleted(account);
  if (!deleted.ok) return { kind: "error", problem: deleted.problem };
  return deleted.value ? { kind: "linkedDeleted", handle } : { kind: "missing", handle };
}
