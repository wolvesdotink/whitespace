// An owner's change of a current member, as pure functions: a new set of
// roles, a revocation, a key added or a key revoked, what the question
// before it says, what the hub's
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
import type { IntlShape } from "react-intl";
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
  | { readonly kind: "revoke"; readonly staff: string }
  /** `POST /staff/members/{staff}/keys`: the key gets `roles`, those the member holds. */
  | {
      readonly kind: "add_key";
      readonly staff: string;
      readonly key: string;
      readonly roles: readonly StaffRole[];
    }
  /** `DELETE /staff/keys/{key_id}`. */
  | {
      readonly kind: "revoke_key";
      readonly staff: string;
      readonly keyId: string;
      /** When the hub added the key, in seconds. */
      readonly added: number;
      /** No other current key of the member remains. */
      readonly last: boolean;
      /** The member holds the owner role. */
      readonly owner: boolean;
      /** This device signs with the key. */
      readonly own: boolean;
    };

/**
 * A key to revoke as the form opens on it, before the read that gives the
 * rest of the change.
 */
export type KeyToRevoke = Pick<
  Extract<Change, { kind: "revoke_key" }>,
  "kind" | "staff" | "keyId" | "own"
>;

/** What a form under a member's row does; `revoke_key` names the key. */
export type Action =
  | { readonly kind: "roles" | "revoke" | "add_key" }
  | { readonly kind: "revoke_key"; readonly keyId: string };

export function sameAction(a: Action, b: Action): boolean {
  return (
    a.kind === b.kind && (a.kind !== "revoke_key" || b.kind !== "revoke_key" || a.keyId === b.keyId)
  );
}

type Member = components["schemas"]["Member"];
type Key = Member["keys"][number];

/** The member's keys that are not revoked, which the row lists: a revoked key never comes back. */
export function currentKeys(member: Member): Key[] {
  return member.keys.filter((key) => key.revoked_at == null);
}

/**
 * A key as a person tells it: the first 8 of its 64 hex digits, which the
 * staff log's full id starts with. They tell a member's keys apart unless
 * someone made a key to look like another; when the key was added, and the
 * full id in the staff log, settle it.
 */
export function shortKeyId(keyId: string): string {
  return keyId.slice(0, 8);
}

/** When the hub added a key, `added` in seconds, to the minute in the reader's zone. */
export function addedText(intl: Pick<IntlShape, "formatDate">, added: number): string {
  return intl.formatDate(added * 1000, { dateStyle: "medium", timeStyle: "short" });
}

/**
 * How a key shows in its member's row: its short id, when it was added,
 * and whether this device signs with it.
 * The person who holds a device tells the owner when they set it up, and
 * their overview shows this device's short id.
 */
export function keyLine(
  t: Format,
  intl: Pick<IntlShape, "formatDate">,
  key: Key,
  ownKeyId: string,
): string {
  return t(key.key_id === ownKeyId ? "keys.key_own" : "keys.key", {
    key: shortKeyId(key.key_id),
    added: addedText(intl, key.enrolled_at),
  });
}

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
 * changes their own row. `intl` joins words and writes times as the locale
 * does.
 */
export function questionOf(
  t: Format,
  intl: Pick<IntlShape, "formatList" | "formatDate">,
  change: Change,
  self: boolean,
): string {
  const names = (roles: readonly StaffRole[]) =>
    intl.formatList(roles.map((role) => t(`role.${role}`)));
  switch (change.kind) {
    case "revoke":
      return [
        t("change.revoke_question", { staff: change.staff }),
        t("change.revoke_facts"),
        ...(self ? [t("change.revoke_self")] : []),
      ].join(" ");
    case "add_key":
      return [
        t("keys.add_question", { staff: change.staff }),
        t("keys.add_facts"),
        change.roles.length === 0
          ? t("keys.add_no_role")
          : t("keys.add_roles", { roles: names(change.roles) }),
        ...change.roles.map((role) => `${t(`role.${role}`)}: ${t(`role_does.${role}`)}`),
      ].join(" ");
    case "revoke_key":
      return [
        t("keys.revoke_question", {
          key: shortKeyId(change.keyId),
          added: addedText(intl, change.added),
          staff: change.staff,
        }),
        t("keys.revoke_facts"),
        ...(change.last ? [t("keys.revoke_last")] : []),
        ...(change.last && change.owner ? [t("keys.revoke_last_owner")] : []),
        ...(change.own ? [t("keys.revoke_own")] : []),
      ].join(" ");
    case "roles":
      break;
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
 * Whether `change`, on the owner's own row when `self`, takes this
 * device's right to manage staff: a revocation, their owner role lost, or
 * the key this device signs with revoked. Once it holds, the hub refuses
 * the same request sent again.
 */
export function dropsOwnOwner(change: Change, self: boolean): boolean {
  switch (change.kind) {
    case "revoke":
      return self;
    case "roles":
      return self && change.lost.includes("owner");
    case "revoke_key":
      return change.own;
    case "add_key":
      return false;
  }
}

/** The sentence for a refusal of a change. */
export type ChangeRefusal =
  | Refusal
  | (AdminMessageId &
      (
        | "change.last_owner"
        | "change.member_revoked"
        | "change.not_found"
        | "keys.last_owner"
        | "keys.not_found"
        | "keys.revoked_meanwhile"
      ));

/** What the hub's answer to a change means for the form. */
export type Sent =
  /** No answer, or one that is not the hub's: the change may hold, so a retry sends the same request. */
  | { readonly kind: "lost" }
  /** The member is gone from the list as the form knew it: the form closes and the list is read again. */
  | { readonly kind: "stale"; readonly refusal: ChangeRefusal }
  | { readonly kind: "refused"; readonly refusal: ChangeRefusal }
  /** A refusal of the key added, shown at its field: `null` for `key_unavailable`, which `unavailableOf` says why. */
  | { readonly kind: "key"; readonly error: (AdminMessageId & "enrol.error.key") | null };

/** What the hub's `error` to `change` means. */
export function sentOf(error: ApiError, change: Change): Sent {
  // As for an enrolment: an answer that is no problem document of the hub,
  // and a server error with no code, say nothing of whether the change
  // holds. The hub answers the same request sent again the same way.
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") {
    switch (knownCode(error, staffProblemCodes)) {
      case "last_owner":
        return {
          kind: "refused",
          refusal: change.kind === "revoke_key" ? "keys.last_owner" : "change.last_owner",
        };
      case "member_revoked":
        return { kind: "stale", refusal: "change.member_revoked" };
      case "not_found":
        return {
          kind: "stale",
          refusal: change.kind === "revoke_key" ? "keys.not_found" : "change.not_found",
        };
      case "key_unavailable":
        if (change.kind === "add_key") return { kind: "key", error: null };
        break;
      case "malformed":
        if (change.kind === "add_key" && error.read().pointer === "/key")
          return { kind: "key", error: "enrol.error.key" };
        break;
      case null:
        if (error.status >= 500) return { kind: "lost" };
        break;
      case "not_staff":
      case "not_yet_valid":
      case "expired":
      case "replayed":
      case "missing_permission":
        break;
    }
  }
  return { kind: "refused", refusal: refusalOf(error) };
}

/**
 * Why the hub refused `keyId` to the member `staff` with `key_unavailable`,
 * which it gives both for another member's key and for a revoked one, as
 * far as `members`, the list read before the question, shows: revoked, if
 * it holds the key or its member revoked, or the key as a current one of
 * `staff`, which the hub refuses only once it is revoked; another member's,
 * if it holds the key as a current one of another current member; and
 * either, if it does not hold the key.
 */
export function unavailableOf(
  members: readonly Member[],
  staff: string,
  keyId: string,
): AdminMessageId & ("keys.error.revoked" | "keys.error.other_member" | "keys.error.unavailable") {
  const holder = members.find((member) => member.keys.some((key) => key.key_id === keyId));
  if (holder === undefined) return "keys.error.unavailable";
  const key = holder.keys.find((each) => each.key_id === keyId);
  return holder.revoked_at != null || key?.revoked_at != null || holder.staff === staff
    ? "keys.error.revoked"
    : "keys.error.other_member";
}

/** What the members read before the question mean for a change of roles, a key added or a key revoked. */
export type Checked =
  /**
   * The member holds the roles the form opened with, or a key is added or
   * revoked: the question asks about the change, with the roles and keys
   * the member holds.
   */
  | { readonly kind: "ask"; readonly change: Change }
  /** Their roles changed since: the form ticks these, and the owner chooses again. */
  | { readonly kind: "moved"; readonly roles: readonly StaffRole[] }
  /** The member or the key revoked is revoked or gone: the form closes and the list is read again. */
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
  change: Change | KeyToRevoke,
): Checked {
  if (!Array.isArray(read)) return { kind: "unread", refusal: refusalOf(read) };
  const member = read.find((each) => each.staff === change.staff);
  if (member === undefined) return { kind: "stale", refusal: "change.not_found" };
  if (typeof member.revoked_at === "number")
    return { kind: "stale", refusal: "change.member_revoked" };
  if (change.kind === "add_key") return { kind: "ask", change: { ...change, roles: member.roles } };
  if (change.kind === "revoke_key") {
    const key = member.keys.find((each) => each.key_id === change.keyId);
    if (key === undefined) return { kind: "stale", refusal: "keys.not_found" };
    if (key.revoked_at != null) return { kind: "stale", refusal: "keys.revoked_meanwhile" };
    const { kind, staff, keyId, own } = change;
    const last = currentKeys(member).every((each) => each.key_id === keyId);
    const owner = member.roles.includes("owner");
    return {
      kind: "ask",
      change: { kind, staff, keyId, own, added: key.enrolled_at, last, owner },
    };
  }
  if (rolesDiffer(member.roles, opened)) return { kind: "moved", roles: member.roles };
  return { kind: "ask", change };
}

/**
 * What the app reads after `change` stood, and what it announces. A change
 * of the owner's roles or a revocation of their own row, or of the key
 * this device signs with, reads `GET /staff/me` again: after revoking
 * themselves the hub answers `not_staff`, after dropping their owner role
 * the Staff section is closed to them, and no screen may offer what the hub
 * now refuses. `held` says that the hub answered a key added with a key
 * the member held already.
 */
export function afterOf(
  change: Change,
  me: string,
  held = false,
): { readonly readMe: boolean; readonly announce: AdminMessageId } {
  switch (change.kind) {
    case "roles":
      return { readMe: change.staff === me, announce: "change.roles_set" };
    case "revoke":
      return { readMe: change.staff === me, announce: "change.revoked" };
    case "add_key":
      return { readMe: false, announce: held ? "keys.held" : "keys.added" };
    case "revoke_key":
      return { readMe: change.own, announce: "keys.revoked" };
  }
}
