// The sections of the admin app and the permission each needs. The
// navigation shows a section only to a member whose `/staff/me` answer
// holds that permission. This is a convenience: the hub checks the
// permission on every request anyway.

import type { components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";

/** A permission as `/staff/me` names it. */
export type Permission = components["schemas"]["Permission"];

export interface Section {
  /** The path of the section's screen. */
  readonly href:
    | "/staff"
    | "/moderation"
    | "/information"
    | "/log"
    | "/transparency"
    | "/infrastructure"
    | "/costs"
    | "/payments"
    | "/collections";
  readonly label: AdminMessageId;
  /** The permission of the hub (crates/modules/staff/README.md, "Roles") the section needs. */
  readonly requires: Permission;
}

export const SECTIONS: readonly Section[] = [
  { href: "/staff", label: "staff.title", requires: "manage_staff" },
  { href: "/moderation", label: "moderation.title", requires: "moderate" },
  { href: "/information", label: "information.title", requires: "manage_staff" },
  { href: "/log", label: "log.title", requires: "read_staff_log" },
  { href: "/transparency", label: "transparency.title", requires: "read_staff_log" },
  { href: "/infrastructure", label: "infra.title", requires: "operate_infrastructure" },
  { href: "/costs", label: "costs.title", requires: "enter_costs" },
  { href: "/payments", label: "payments.title", requires: "enter_costs" },
  { href: "/collections", label: "collections.title", requires: "curate" },
];

/** The sections a member with `permissions` may open, in the order of `SECTIONS`. */
export function sectionsFor(permissions: readonly Permission[]): Section[] {
  return SECTIONS.filter((section) => permissions.includes(section.requires));
}
