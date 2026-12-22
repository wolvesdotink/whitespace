// What the hub's refusal of a staff request means for the person at the
// desk. The codes are those of staff protocol section 4 that any staff
// request can get, and the hub's rate limit.

import {
  type ApiError,
  type ApiProblem,
  knownCode,
  staffProblemCodes,
} from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";

/** The sentence for each refusal. */
export type Refusal = AdminMessageId &
  (
    | "refusal.not_staff"
    | "refusal.clock"
    | "refusal.replayed"
    | "refusal.missing_permission"
    | "refusal.sign_in_required"
    | "refusal.rate_limited"
    | "refusal.unreachable"
    | "refusal.other"
  );

/** The sentence for `error`. A code this app does not know gets the general one. */
export function refusalOf(error: ApiError): Refusal {
  switch (error.kind) {
    case "network":
      return "refusal.unreachable";
    case "problem":
      return problemRefusal(error);
    case "response":
    case "redirect":
    case "signature":
    case "request":
      return "refusal.other";
  }
}

function problemRefusal(problem: ApiProblem): Refusal {
  if (problem.is("rate_limited")) return "refusal.rate_limited";
  if (problem.is("sign_in_required")) return "refusal.sign_in_required";
  switch (knownCode(problem, staffProblemCodes)) {
    case "not_staff":
      return "refusal.not_staff";
    case "not_yet_valid":
    case "expired":
      return "refusal.clock";
    case "replayed":
      return "refusal.replayed";
    case "missing_permission":
      return "refusal.missing_permission";
    case "malformed":
    case "not_found":
    case "key_unavailable":
    case "member_revoked":
    case "last_owner":
    case null:
      return "refusal.other";
  }
}

/**
 * Whether `refusal` says that this member's roles or keys changed since
 * `GET /staff/me` was read: the app reads it again, so no screen keeps
 * offering what the hub now refuses.
 */
export function readsMeAgain(refusal: AdminMessageId): boolean {
  return refusal === "refusal.missing_permission" || refusal === "refusal.not_staff";
}

/**
 * Whether `refusal` of `GET /staff/me`, read again while signed in, ends
 * the sign-in. Only `not_staff` says the key no longer signs for this
 * member; any other failure says nothing of them.
 */
export function endsSignIn(refusal: Refusal): boolean {
  return refusal === "refusal.not_staff";
}
