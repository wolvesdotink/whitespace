// What a role may do, as the organisations module states it ("Roles" in
// crates/modules/organisations/README.md). It decides only what the app
// offers: the hub checks each request again and has the last word.

import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { VOICES_OFFERED } from "../members/offered";
import type { Offers, RoleWords } from "../members/roles";
import { type OrganisationEntry, ROLES, type Role } from "./api";

export const ROLE_WORDS: RoleWords<Role> = {
  name: (role, intl) => intl.formatMessage({ id: `organisations.role.${role}` }),
  // `roleDoes` speaks of publishing, and for an admin of requests to work together.
  means: (role, intl) => {
    const does = VOICES_OFFERED && (role !== "admin" || COLLABORATIONS_OFFERED);
    return intl.formatMessage({ id: `organisations.${does ? "roleDoes" : "roleMeans"}.${role}` });
  },
};

/** The roles up to and including `role`, lowest first. */
function upTo(role: Role): readonly Role[] {
  return ROLES.slice(0, ROLES.indexOf(role) + 1);
}

/** The roles a person may invite with, lowest first; none for who invites nobody. */
export function invites({ role }: OrganisationEntry): readonly Role[] {
  return role === "admin" || role === "owner" ? upTo(role) : [];
}

/**
 * What a person may do to a member with the role `member`. They may lower
 * their own role, and leave instead of removing themselves.
 */
export function offers(own: OrganisationEntry, member: Role, self: boolean): Offers<Role> {
  const given = upTo(own.role);
  if (self) return { roles: given.filter((role) => !upTo(role).includes(member)), remove: false };
  const remove = invites(own).includes(member);
  return { roles: remove ? given.filter((role) => role !== member) : [], remove };
}
