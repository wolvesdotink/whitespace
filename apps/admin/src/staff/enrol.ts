// An owner's enrolment of a staff member, as pure functions: the roles the
// form offers with what each can do, the check of a staff key's text, the
// body sent, what the question before it says, and what the hub's answer
// means for the form. The rules are those of section 5 of
// docs/protocol/staff.md and of `Role::permissions` in
// crates/modules/staff/src/lib.rs.

import {
  type ApiError,
  type components,
  knownCode,
  staffProblemCodes,
} from "@whitespace/api-client";
import type { StaffRole } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { Format } from "../moderation/decision";
import { type Refusal, refusalOf } from "./refusal";

export type NewMember = components["schemas"]["NewMember"];

/**
 * The roles the form offers, in the hub's order. Each has a name,
 * `role.<role>`, and a sentence of what it can and cannot do,
 * `role_does.<role>`, in the admin messages; a test holds this list to the
 * hub's set in api/openapi.json, so a new role fails it until it has both.
 */
export const ROLES = [
  "owner",
  "moderator",
  "operator",
  "finance",
  "auditor",
  "curator",
] as const satisfies readonly StaffRole[];

/**
 * A staff key's text (section 1): the tag byte 0x31 and the 1952-byte
 * ML-DSA-65 public key, 1953 bytes, in base64url without padding. 1953 is
 * 651 groups of 3 bytes, so 2604 characters with no partial group. The tag's
 * top six bits, 001100, are `M`; its low two, 01, start the second character,
 * which is then one of `Q` to `Z` and `a` to `f`. The hub's parse stays the
 * last word: this only keeps a text that cannot be a staff key from leaving
 * the page.
 */
const STAFF_KEY = /^M[Q-Za-f][A-Za-z0-9_-]{2602}$/;

/**
 * The staff key in `text`, or `null` if it cannot be one. White space, as a
 * copy from a message brings, also inside the long text where a mail wraps
 * it, is dropped; base64url holds none.
 */
export function parseStaffKey(text: string): string | null {
  const joined = text.replace(/\s/g, "");
  return STAFF_KEY.test(joined) ? joined : null;
}

/** What the owner has typed and chosen so far. */
export interface Draft {
  readonly key: string;
  readonly roles: readonly StaffRole[];
}

export const EMPTY_DRAFT: Draft = { key: "", roles: [] };

/** A part of the form that a sentence can stand at. */
export type Field = "key" | "roles";

/** The sentence at each field. */
export type FieldError = AdminMessageId &
  ("enrol.error.key" | "enrol.error.key_unavailable" | "enrol.error.roles");

/**
 * The body for `draft`, its roles in the order of `ROLES`; or the
 * sentence at each field the form refuses. A draft with no role is
 * refused: such a member could do nothing until an owner gave them a role,
 * so the key would be enrolled for nothing.
 */
export function bodyOf(
  draft: Draft,
):
  | { readonly ok: true; readonly body: NewMember }
  | { readonly ok: false; readonly errors: Partial<Record<Field, FieldError>> } {
  const key = parseStaffKey(draft.key);
  const roles = ROLES.filter((role) => draft.roles.includes(role));
  if (key !== null && roles.length > 0) return { ok: true, body: { key, roles } };
  return {
    ok: false,
    errors: {
      ...(key === null && { key: "enrol.error.key" }),
      ...(roles.length === 0 && { roles: "enrol.error.roles" }),
    },
  };
}

/**
 * What the question before the enrolment says: the roles with what each
 * can do, from when they hold, and how to take them back. `list` joins
 * words as the locale does.
 */
export function questionOf(t: Format, list: (items: string[]) => string, body: NewMember): string {
  const names = list(body.roles.map((role) => t(`role.${role}`)));
  return [
    t("enrol.question", { roles: names }),
    ...body.roles.map((role) => `${t(`role.${role}`)}: ${t(`role_does.${role}`)}`),
    t("enrol.question_next"),
    t("enrol.question_undo"),
  ].join(" ");
}

/**
 * Whether the member the hub answered holds other roles than were sent:
 * a key enrolled already answers its member with the roles it has.
 */
export function rolesDiffer(sent: readonly StaffRole[], held: readonly StaffRole[]): boolean {
  return sent.length !== held.length || sent.some((role) => !held.includes(role));
}

/** What the hub's answer to an enrolment means for the form. */
export type Sent =
  /** No answer, or one that is not the hub's: the member may be enrolled, so a retry sends the same body. */
  | { readonly kind: "lost" }
  /** A refusal that names the key. */
  | { readonly kind: "field"; readonly error: FieldError }
  | { readonly kind: "refused"; readonly refusal: Refusal };

export function sentOf(error: ApiError): Sent {
  // An answer that is no problem document of the hub, and a server error
  // with no code, say nothing of whether the hub enrolled the key, so they
  // count as lost, as no answer does.
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") {
    switch (knownCode(error, staffProblemCodes)) {
      case "key_unavailable":
        return { kind: "field", error: "enrol.error.key_unavailable" };
      case "malformed":
        if (error.read().pointer === "/key") return { kind: "field", error: "enrol.error.key" };
        break;
      case null:
        if (error.status >= 500) return { kind: "lost" };
        break;
      case "not_staff":
      case "not_yet_valid":
      case "expired":
      case "replayed":
      case "missing_permission":
      case "not_found":
      case "member_revoked":
      case "last_owner":
        break;
    }
  }
  return { kind: "refused", refusal: refusalOf(error) };
}
