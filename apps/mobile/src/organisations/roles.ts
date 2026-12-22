// What a role may do, as the organisations module states it ("Roles" in
// crates/modules/organisations/README.md). It decides only what the app
// offers: the hub checks each request again and has the last word.

import type { IntlShape } from "react-intl";
import { ROLES, type Role } from "./api";

/** The roles up to and including `role`, lowest first. */
export function upTo(role: Role): readonly Role[] {
  return ROLES.slice(0, ROLES.indexOf(role) + 1);
}

/** A role's name in the person's language. */
export function roleName(role: Role, intl: IntlShape): string {
  return intl.formatMessage({ id: `organisations.role.${role}` });
}

/** Whether `role` invites people and manages members. */
export function manages(role: Role): boolean {
  return role === "admin" || role === "owner";
}

/**
 * What a person with the role `own` may do to a member with the role
 * `member`: the roles they may give instead, and whether they may remove
 * them. A person may lower their own role, and leaves instead of removing
 * themselves.
 */
export function offers(own: Role, member: Role, self: boolean) {
  if (self)
    return { roles: upTo(own).filter((role) => !upTo(role).includes(member)), remove: false };
  const allowed = manages(own) && upTo(own).includes(member);
  return { roles: allowed ? upTo(own).filter((role) => role !== member) : [], remove: allowed };
}
