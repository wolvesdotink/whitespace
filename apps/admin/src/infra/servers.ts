// What the Infrastructure section says about the operations service's
// answer to `GET /ops/servers` (bins/ws-ops/README.md), as pure functions,
// so each status and each refusal has a case of its own without a browser.

import {
  type ApiError,
  type ApiProblem,
  knownCode,
  type opsComponents,
  opsProblemCodes,
} from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import { type Refusal, refusalOf } from "../staff/refusal";

export type OpsServer = opsComponents["schemas"]["OpsServer"];
type ServerStatus = opsComponents["schemas"]["ServerStatus"];

const STATUSES: Record<ServerStatus, AdminMessageId> = {
  running: "infra.status.running",
  initializing: "infra.status.initializing",
  starting: "infra.status.starting",
  stopping: "infra.status.stopping",
  off: "infra.status.off",
  deleting: "infra.status.deleting",
  migrating: "infra.status.migrating",
  rebuilding: "infra.status.rebuilding",
  unknown: "infra.status.unknown",
  unrecognised: "infra.status.unrecognised",
};

/**
 * The status in a word. Taken as a string: a newer service can send a
 * status this version has no word for, which reads as `unrecognised`.
 */
export function statusWord(status: string): AdminMessageId {
  return known(status) ? STATUSES[status] : STATUSES.unrecognised;
}

function known(status: string): status is ServerStatus {
  return Object.hasOwn(STATUSES, status);
}

/**
 * The lines of a server's entry below its name and status, in the reader's
 * language. Every string of the service shows its hidden characters.
 */
export function serverLines(intl: IntlShape, server: OpsServer): string[] {
  const say = (id: AdminMessageId, values?: Record<string, string | number>) =>
    intl.formatMessage({ id }, values);
  const service = server.service == null ? null : plain(server.service);
  const role = server.role == null ? null : plain(server.role);
  return [
    say("infra.type", {
      type: plain(server.server_type),
      cores: server.cores,
      memory: intl.formatNumber(server.memory_gb),
      disk: server.disk_gb,
    }),
    say("infra.location", { location: plain(server.location), country: plain(server.country) }),
    say("infra.created", {
      at: intl.formatDate(server.created * 1000, { dateStyle: "medium", timeStyle: "short" }),
    }),
    service !== null && role !== null
      ? say("infra.labels", { service, role })
      : service !== null
        ? say("infra.label_service", { service })
        : role !== null
          ? say("infra.label_role", { role })
          : say("infra.unlabelled"),
  ];
}

/** The sentence for a failed read: a staff refusal, or one of the service's own. */
export type InfraRefusal =
  | Refusal
  | (AdminMessageId &
      (
        | "infra.refusal.token_refused"
        | "infra.refusal.provider_rate_limited"
        | "infra.refusal.provider_unavailable"
        | "infra.refusal.provider_answer_unusable"
        | "infra.refusal.servers_changed"
        | "infra.refusal.unreachable"
        | "infra.refusal.not_ops"
        | "infra.refusal.other"
      ));

/**
 * The sentence for `error`. The staff refusals read as in every section;
 * the general sentences of those name the hub, so the service gets its own
 * for no answer, an answer that is not its own, and any other failure.
 */
export function infraRefusalOf(error: ApiError): InfraRefusal {
  switch (error.kind) {
    case "network":
      return "infra.refusal.unreachable";
    case "response":
    case "redirect":
      return "infra.refusal.not_ops";
    case "problem":
      return problemRefusal(error);
    case "signature":
    case "request":
      return "infra.refusal.other";
  }
}

function problemRefusal(problem: ApiProblem): InfraRefusal {
  const code = knownCode(problem, opsProblemCodes);
  if (code !== null) return `infra.refusal.${code}`;
  const staff = refusalOf(problem);
  return staff === "refusal.other" ? "infra.refusal.other" : staff;
}

/**
 * Until when reading again most likely gives the same answer, in
 * milliseconds since the Unix epoch, by the service's own clock: its `Date`
 * plus `Retry-After`, which its 502 carries. `null` for any other answer,
 * for one without both, and for a refused token, which waiting does not
 * heal: a new token and a restart help at once. The page reads no clock of
 * the device: the time is the service's, shown in the reader's zone.
 */
export function retryAt(error: ApiError): number | null {
  if (error.kind !== "problem") return null;
  const code = knownCode(error, opsProblemCodes);
  if (code === null || code === "token_refused") return null;
  return retryAfter(error);
}

/** The service's `Date` plus `Retry-After` of `problem`, or `null` without both. */
export function retryAfter(problem: ApiProblem): number | null {
  const { headers } = problem.read();
  const after = headers.get("Retry-After") ?? "";
  const date = Date.parse(headers.get("Date") ?? "");
  if (!/^\d{1,9}$/.test(after) || Number.isNaN(date)) return null;
  return date + Number(after) * 1000;
}
