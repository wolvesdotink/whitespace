// What the Infrastructure section says around `POST /ops/servers/{id}/reboot`
// and `GET /ops/servers/{id}/reboot/{action_id}` (bins/ws-ops/README.md,
// "Rebooting a server" and "How a reboot ended"), as pure functions: which
// servers offer it, the question before it, and the sentence for each answer.

import {
  type ApiError,
  knownCode,
  opsActionProblemCodes,
  opsProblemCodes,
  opsReadProblemCodes,
} from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import { readsMeAgain } from "../staff/refusal";
import { infraRefusalOf, type OpsServer, retryAfter, retryAt } from "./servers";

/** The service takes a reboot only for a server the list shows with a label `service`. */
export function rebootable(server: OpsServer): boolean {
  return server.service != null;
}

/** The question before the request: the server by name, id and role, and what a reboot does. */
export function rebootQuestion(intl: IntlShape, server: OpsServer): string {
  const name = plain(server.name);
  const id = String(server.id);
  const who =
    server.role == null
      ? intl.formatMessage({ id: "infra.reboot.who" }, { name, id })
      : intl.formatMessage({ id: "infra.reboot.who_role" }, { name, id, role: plain(server.role) });
  return intl.formatMessage({ id: "infra.reboot.question" }, { who });
}

/**
 * What the page says after an answer. `alert` marks a sentence that is not
 * an accepted reboot, or one that has not ended or ended well; `readMe` a
 * refusal after which the app reads `GET /staff/me` again; `code` the
 * provider's code of a failed reboot, of the form the service guarantees.
 */
export interface RebootSaid {
  readonly sentence: AdminMessageId;
  readonly alert: boolean;
  readonly retryAt: number | null;
  readonly readMe: boolean;
  readonly code?: string;
}

/**
 * What the page knows of a server's accepted reboot in this visit: the
 * action id of the 202, and what the last read of it said, if any.
 */
export interface Held {
  readonly action: number;
  readonly end: RebootSaid | null;
}

function alertSaid(sentence: AdminMessageId, at: number | null = null): RebootSaid {
  return { sentence, alert: true, retryAt: at, readMe: readsMeAgain(sentence) };
}

/** A member of an answer the client did not check against the schema; undefined when the answer is no object. */
function member(answer: unknown, name: string): unknown {
  return typeof answer === "object" && answer !== null ? Reflect.get(answer, name) : undefined;
}

/** The statuses of an action this version has words for; `error` is not an accepted reboot. */
const STATUSES: readonly unknown[] = ["running", "success", "unrecognised", "error"];

/**
 * What a 202 says, and in `keep` what the page holds of the server's
 * reboot from now on. The client does not check the answer against the
 * schema, so the answer is read as unknown: one that is no object, an id
 * that is no action id, or a status this version does not know, says that
 * the answer cannot be read, never that a reboot was accepted. An action
 * that failed at once says so; the service keeps it for a minute only, so
 * its id is not kept, and a new one ends what the page held of an earlier
 * reboot, which the service no longer answers for.
 * Otherwise the service answers every request for the server within five
 * minutes with the same action, so an id the page already holds for the
 * server is the reboot it was told of earlier, not a new one, and keeps what
 * the page read of it. A new action replaces it.
 */
export function acceptedSaid(
  answer: unknown,
  held: Held | undefined,
): { readonly said: RebootSaid; readonly keep: Held | undefined } {
  const said = (sentence: AdminMessageId, alert: boolean): RebootSaid => ({
    sentence,
    alert,
    retryAt: null,
    readMe: false,
  });
  const [id, status] = [member(answer, "action_id"), member(answer, "status")];
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 0 || !STATUSES.includes(status)) {
    return { said: said("infra.reboot.unreadable", true), keep: held };
  }
  if (status === "error") {
    return {
      said: said("infra.reboot.failed", true),
      keep: id === held?.action ? held : undefined,
    };
  }
  if (id === held?.action) return { said: said("infra.reboot.repeat", false), keep: held };
  return { said: said("infra.reboot.accepted", false), keep: { action: id, end: null } };
}

/**
 * The sentence for a failed reboot. No answer, or one that is not the
 * service's, says nothing of whether the provider was asked. After the
 * provider did not answer usably it may still have accepted, so neither
 * sentence names a time to ask again.
 */
export function refusedSaid(error: ApiError): RebootSaid {
  switch (error.kind) {
    case "network":
    case "response":
    case "redirect":
      return alertSaid("infra.reboot.lost");
    case "signature":
    case "request":
      return alertSaid("infra.refusal.other");
    case "problem":
      break;
  }
  const action = knownCode(error, opsActionProblemCodes);
  if (action !== null) return alertSaid(`infra.reboot.${action}`);
  const code = knownCode(error, opsProblemCodes);
  if (code === "provider_unavailable" || code === "provider_answer_unusable") {
    return alertSaid(`infra.reboot.${code}`);
  }
  const refusal = infraRefusalOf(error);
  return alertSaid(refusal, retryAt(error));
}

/** The provider's code of a failed action, as the service passes it on. */
const ERROR_CODE = /^[a-z0-9_]{1,64}$/;

/**
 * What a read of the reboot `action` says. The client does not check the
 * answer against the schema: one that is no object, an answer about another action, a status this
 * version does not know, or a code of another form says that the page
 * cannot show it. `running` may be the service's kept answer of up to a
 * minute ago, and its sentence says so.
 */
export function endSaid(answer: unknown, action: number): RebootSaid {
  const [status, code] = [member(answer, "status"), member(answer, "error_code")];
  if (member(answer, "action_id") !== action) return alertSaid("infra.reboot.end.unreadable");
  switch (status) {
    case "running":
    case "success":
      return { sentence: `infra.reboot.end.${status}`, alert: false, retryAt: null, readMe: false };
    case "unrecognised":
      return alertSaid("infra.reboot.end.unrecognised");
    case "error":
      if (code == null) return alertSaid("infra.reboot.end.error_uncoded");
      if (typeof code === "string" && ERROR_CODE.test(code)) {
        return { ...alertSaid("infra.reboot.end.error"), code };
      }
      return alertSaid("infra.reboot.end.unreadable");
    default:
      return alertSaid("infra.reboot.end.unreadable");
  }
}

/**
 * The sentence for a failed read of a reboot. Reading changes nothing, so
 * a lost answer says to check again. A code this version does not know
 * says that the page cannot show it.
 */
export function endRefusedSaid(error: ApiError): RebootSaid {
  switch (error.kind) {
    case "network":
    case "response":
    case "redirect":
      return alertSaid("infra.reboot.end.lost");
    case "signature":
    case "request":
      return alertSaid("infra.refusal.other");
    case "problem":
      break;
  }
  switch (knownCode(error, opsReadProblemCodes)) {
    case "action_not_found":
      return alertSaid("infra.reboot.end.action_not_found");
    case "read_too_soon":
      return alertSaid("infra.reboot.end.read_too_soon", retryAfter(error));
    case null:
      break;
  }
  const refusal = infraRefusalOf(error);
  if (refusal === "infra.refusal.other") return alertSaid("infra.reboot.end.unreadable");
  return alertSaid(refusal, retryAt(error));
}
