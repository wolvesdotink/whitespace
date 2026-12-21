// What the Infrastructure section says around `POST /ops/servers/{id}/reboot`
// (bins/ws-ops/README.md, "Rebooting a server"), as pure functions: which
// servers offer it, the question before it, and the sentence for each answer.

import {
  type ApiError,
  knownCode,
  opsActionProblemCodes,
  opsProblemCodes,
} from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import { readsMeAgain } from "../staff/refusal";
import { infraRefusalOf, type OpsServer, retryAt } from "./servers";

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
 * an accepted reboot; `readMe` a refusal after which the app reads
 * `GET /staff/me` again.
 */
export interface RebootSaid {
  readonly sentence: AdminMessageId;
  readonly alert: boolean;
  readonly retryAt: number | null;
  readonly readMe: boolean;
}

/** The statuses of an action this version has words for; `error` is not an accepted reboot. */
const STATUSES: readonly unknown[] = ["running", "success", "unrecognised", "error"];

/**
 * What a 202 says, and in `keep` the action id the page holds for the
 * server from now on. The client does not check the answer against the
 * schema, so both members are read as unknown: an id that is no action id,
 * or a status this version does not know, says that the answer cannot be
 * read, never that a reboot was accepted. An action that failed at once
 * says so; the service keeps it for a minute only, so its id is not kept.
 * Otherwise the service answers every request for the server within five
 * minutes with the same action, so an id the page already holds for the
 * server is the reboot it was told of earlier, not a new one.
 */
export function acceptedSaid(
  answer: { readonly action_id: unknown; readonly status: unknown },
  held: number | undefined,
): { readonly said: RebootSaid; readonly keep: number | undefined } {
  const said = (sentence: AdminMessageId, alert: boolean): RebootSaid => ({
    sentence,
    alert,
    retryAt: null,
    readMe: false,
  });
  const { action_id: id, status } = answer;
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 0 || !STATUSES.includes(status)) {
    return { said: said("infra.reboot.unreadable", true), keep: held };
  }
  if (status === "error") return { said: said("infra.reboot.failed", true), keep: held };
  return {
    said: said(id === held ? "infra.reboot.repeat" : "infra.reboot.accepted", false),
    keep: id,
  };
}

/**
 * The sentence for a failed reboot. No answer, or one that is not the
 * service's, says nothing of whether the provider was asked. After the
 * provider did not answer usably it may still have accepted, so neither
 * sentence names a time to ask again.
 */
export function refusedSaid(error: ApiError): RebootSaid {
  const said = (sentence: AdminMessageId, at: number | null = null): RebootSaid => ({
    sentence,
    alert: true,
    retryAt: at,
    readMe: readsMeAgain(sentence),
  });
  switch (error.kind) {
    case "network":
    case "response":
    case "redirect":
      return said("infra.reboot.lost");
    case "signature":
    case "request":
      return said("infra.refusal.other");
    case "problem":
      break;
  }
  const action = knownCode(error, opsActionProblemCodes);
  if (action !== null) return said(`infra.reboot.${action}`);
  const code = knownCode(error, opsProblemCodes);
  if (code === "provider_unavailable" || code === "provider_answer_unusable") {
    return said(`infra.reboot.${code}`);
  }
  const refusal = infraRefusalOf(error);
  return said(refusal, retryAt(error));
}
