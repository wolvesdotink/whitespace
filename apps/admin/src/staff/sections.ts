// The sections of the admin app and the permission each needs. The
// navigation shows a section only to a member whose `/staff/me` answer
// holds that permission. This is a convenience: the hub checks the
// permission on every request anyway.

import type { AdminMessageId } from "@whitespace/i18n/admin";

export interface Section {
  /** The path of the section's screen. */
  readonly href: "/staff";
  readonly label: AdminMessageId;
  /** The permission of the hub (crates/modules/staff/README.md, "Roles") the section needs. */
  readonly requires: string;
}

export const SECTIONS: readonly Section[] = [
  { href: "/staff", label: "staff.title", requires: "manage_staff" },
];

/**
 * The sections a member with `permissions` may open, in the order of
 * `SECTIONS`. The hub's API document names the permissions by their Rust
 * variants, while the hub answers their snake case names, so they are read
 * as plain strings here.
 */
export function sectionsFor(permissions: readonly string[]): Section[] {
  return SECTIONS.filter((section) => permissions.includes(section.requires));
}
