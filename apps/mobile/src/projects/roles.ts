// What a role may do, as the projects module states it ("Roles" and
// "Archiving" in crates/modules/projects/README.md). It decides only what
// the app offers: the hub checks each request again and has the last word.

import { PROJECTS_OFFERED } from "../members/offered";
import type { Offers, RoleWords } from "../members/roles";
import { type ProjectEntry, ROLES, type Role } from "./api";

export const ROLE_WORDS: RoleWords<Role> = {
  name: (role, intl) => intl.formatMessage({ id: `projects.role.${role}` }),
  // `roleDoes` speaks of posts, stories and money, which a project gets once it can be public.
  means: (role, intl) =>
    intl.formatMessage({ id: `projects.${PROJECTS_OFFERED ? "roleDoes" : "roleMeans"}.${role}` }),
};

/** The roles a person may invite with. Nobody is invited as the owner, or to an archived project. */
export function invites({ role, archived }: ProjectEntry): readonly Role[] {
  return archived || role === "contributor" ? [] : ["contributor", "admin"];
}

/** Whether a person may change the name and the description. */
export const editsWords = ({ role, archived }: ProjectEntry) => !archived && role !== "contributor";

/**
 * What a person may do to a member with the role `member`. Nobody changes
 * or removes the owner, who alone may give that role away. An admin may
 * lower their own role, and leaves instead of removing themselves.
 */
export function offers(own: ProjectEntry, member: Role, self: boolean): Offers<Role> {
  if (invites(own).length === 0 || member === "owner") return { roles: [], remove: false };
  if (self) return { roles: ["contributor"], remove: false };
  const given = own.role === "owner" ? ROLES : invites(own);
  return { roles: given.filter((role) => role !== member), remove: true };
}

/**
 * The same for whoever acts for an organisation, and nothing to the
 * organisation's own membership. Whom it named does at most what an admin
 * does: only its owners and admins, who manage it (`manages`), hand over.
 */
export const actingOffers =
  (manages: boolean) =>
  (own: ProjectEntry, member: Role, self: boolean): Offers<Role> =>
    self
      ? { roles: [], remove: false }
      : offers(own.role === "owner" && !manages ? { ...own, role: "admin" } : own, member, false);
