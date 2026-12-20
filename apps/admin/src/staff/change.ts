// An owner's change of a current member, as pure functions: a new set of
// roles or a revocation, what the question before it says, what the hub's
// answer means for the form, and what the app reads after it. The rules
// are those of section 5 of docs/protocol/staff.md and of
// crates/modules/staff/README.md.

import {
  type ApiError,
  type components,
  knownCode,
  staffProblemCodes,
} from "@whitespace/api-client";
import type { StaffRole } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { Format } from "../moderation/decision";
import { ROLES, rolesDiffer } from "./enrol";
import { type Refusal, refusalOf } from "./refusal";

/** A change of the member `staff`. */
export type Change =
  /** `PUT /staff/members/{staff}/roles`: exactly `roles`, which differ from those held. */
  | {
      readonly kind: "roles";
      readonly staff: string;
      readonly roles: readonly StaffRole[];
      readonly gained: readonly StaffRole[];
      readonly lost: readonly StaffRole[];
    }
  /** `DELETE /staff/members/{staff}`. */
  | { readonly kind: "revoke"; readonly staff: string };

/**
 * The change that gives `staff`, who holds `held`, exactly `chosen`, each
 * list in the order of `ROLES`; or `null` when nothing would change, so no
 * request goes out. No role at all is allowed: unlike a revocation, it can
 * be given back without a new key.
 */
export function rolesChange(
  staff: string,
  held: readonly StaffRole[],
  chosen: readonly StaffRole[],
): Change | null {
  if (!rolesDiffer(chosen, held)) return null;
  const roles = ROLES.filter((role) => chosen.includes(role));
  return {
    kind: "roles",
    staff,
    roles,
    gained: roles.filter((role) => !held.includes(role)),
    lost: ROLES.filter((role) => held.includes(role) && !chosen.includes(role)),
  };
}

/**
 * What the question before `change` says. `self` is true when the owner
 * changes their own row. `list` joins words as the locale does.
 */
export function questionOf(
  t: Format,
  list: (items: string[]) => string,
  change: Change,
  self: boolean,
): string {
  const names = (roles: readonly StaffRole[]) => list(roles.map((role) => t(`role.${role}`)));
  if (change.kind === "revoke") {
    return [
      t("change.revoke_question", { staff: change.staff }),
      t("change.revoke_facts"),
      ...(self ? [t("change.revoke_self")] : []),
    ].join(" ");
  }
  const { gained, lost, roles } = change;
  return [
    t("change.roles_question", { staff: change.staff }),
    ...(gained.length > 0 ? [t("change.gains", { roles: names(gained) })] : []),
    ...gained.map((role) => `${t(`role.${role}`)}: ${t(`role_does.${role}`)}`),
    ...(lost.length > 0 ? [t("change.loses", { roles: names(lost) })] : []),
    ...(roles.length === 0 ? [t("change.no_role")] : []),
    t("change.next"),
    ...(dropsOwnOwner(change, self) ? [t("change.self_owner")] : []),
  ].join(" ");
}

/**
 * Whether `change`, on the owner's own row when `self`, takes their right
 * to manage staff: a revocation, or their owner role lost. Once it holds,
 * the hub refuses the same request sent again.
 */
export function dropsOwnOwner(change: Change, self: boolean): boolean {
  return self && (change.kind === "revoke" || change.lost.includes("owner"));
}

/** The sentence for a refusal of a change. */
export type ChangeRefusal =
  | Refusal
  | (AdminMessageId & ("change.last_owner" | "change.member_revoked" | "change.not_found"));

/** What the hub's answer to a change means for the form. */
export type Sent =
  /** No answer, or one that is not the hub's: the change may hold, so a retry sends the same request. */
  | { readonly kind: "lost" }
  /** The member is gone from the list as the form knew it: the form closes and the list is read again. */
  | { readonly kind: "stale"; readonly refusal: ChangeRefusal }
  | { readonly kind: "refused"; readonly refusal: ChangeRefusal };

export function sentOf(error: ApiError): Sent {
  // As for an enrolment: an answer that is no problem document of the hub,
  // and a server error with no code, say nothing of whether the change
  // holds. The hub answers the same request sent again the same way.
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") {
    switch (knownCode(error, staffProblemCodes)) {
      case "last_owner":
        return { kind: "refused", refusal: "change.last_owner" };
      case "member_revoked":
        return { kind: "stale", refusal: "change.member_revoked" };
      case "not_found":
        return { kind: "stale", refusal: "change.not_found" };
      case null:
        if (error.status >= 500) return { kind: "lost" };
        break;
      case "not_staff":
      case "not_yet_valid":
      case "expired":
      case "replayed":
      case "missing_permission":
      case "malformed":
      case "key_unavailable":
        break;
    }
  }
  return { kind: "refused", refusal: refusalOf(error) };
}

/** What the members read before the question mean for a change of roles. */
export type Checked =
  /** The member holds the roles the form opened with: the question asks about the change. */
  | { readonly kind: "ask"; readonly change: Change }
  /** Their roles changed since: the form ticks these, and the owner chooses again. */
  | { readonly kind: "moved"; readonly roles: readonly StaffRole[] }
  /** The member is revoked or gone: the form closes and the list is read again. */
  | { readonly kind: "stale"; readonly refusal: ChangeRefusal }
  /** The read failed: nothing is sent, and the form keeps what was chosen. */
  | { readonly kind: "unread"; readonly refusal: Refusal };

/**
 * What `read`, the answer of `GET /staff/members` read just before the
 * question, means for `change`, which was computed against `opened`, the
 * roles the form opened with. The hub sets exactly the roles sent, so a
 * change computed against roles that are gone would undo another owner's.
 */
export function checkedOf(
  read: components["schemas"]["Member"][] | ApiError,
  opened: readonly StaffRole[],
  change: Change,
): Checked {
  if (!Array.isArray(read)) return { kind: "unread", refusal: refusalOf(read) };
  const member = read.find((each) => each.staff === change.staff);
  if (member === undefined) return { kind: "stale", refusal: "change.not_found" };
  if (typeof member.revoked_at === "number")
    return { kind: "stale", refusal: "change.member_revoked" };
  if (rolesDiffer(member.roles, opened)) return { kind: "moved", roles: member.roles };
  return { kind: "ask", change };
}

/**
 * What the app reads after `change` stood, and what it announces. A change
 * of the owner's own row reads `GET /staff/me` again: after revoking
 * themselves the hub answers `not_staff`, after dropping their owner role
 * the Staff section is closed to them, and no screen may offer what the hub
 * now refuses.
 */
export function afterOf(
  change: Change,
  me: string,
): { readonly readMe: boolean; readonly announce: AdminMessageId } {
  return {
    readMe: change.staff === me,
    announce: change.kind === "revoke" ? "change.revoked" : "change.roles_set",
  };
}
