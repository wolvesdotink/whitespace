// What the Infrastructure section says about the operations service's
// answer to `GET /ops/servers/{id}/load` (bins/ws-ops/README.md), as pure
// functions: a server without numbers gets a sentence that says so, and
// never a zero.

import {
  type ApiError,
  knownCode,
  opsActionProblemCodes,
  type opsComponents,
} from "@whitespace/api-client";
import type { StaffOpsClient } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { say } from "./lines";
import { type InfraRefusal, infraRefusalOf, type OpsServer } from "./servers";

export type ServerLoad = opsComponents["schemas"]["ServerLoad"];

const HOUR = 3600;
/** The hours the service answers for. */
const HOURS = 24;

/** The loads read so far, by server, and what ended the reads before the last server. */
export interface Loads {
  readonly reading: boolean;
  readonly read: ReadonlyMap<number, ServerLoad | LoadRefused>;
  readonly ended: ApiError | null;
}

export const NO_LOADS: Loads = { reading: true, read: new Map(), ended: null };

/**
 * Reads the load of each server, one after another, so that a page holds one
 * of the service's eight places for them, and shows each as it comes. A
 * failure that the next server would meet too ends the reads and is the
 * answer. Shows nothing more once `signal` is aborted.
 */
export async function readLoads(
  ops: Pick<StaffOpsClient, "load">,
  servers: readonly OpsServer[],
  signal: AbortSignal,
  show: (loads: Loads) => void,
): Promise<ApiError | null> {
  const read = new Map<number, ServerLoad | LoadRefused>();
  for (const { id } of servers) {
    const answer = await ops.load(id, signal);
    if (signal.aborted) return null;
    if (answer.ok) {
      read.set(id, answer.data);
    } else {
      const refused = loadRefusedOf(answer.error);
      if (!refused.alone) {
        show({ reading: false, read, ended: answer.error });
        return answer.error;
      }
      read.set(id, refused);
    }
    show({ reading: true, read: new Map(read), ended: null });
  }
  show({ reading: false, read, ended: null });
  return null;
}

/**
 * What a server's entry says of its load: that it is being read, why it is
 * not here, its lines, or nothing where the reads ended before this server.
 */
export function loadSaid(intl: IntlShape, server: OpsServer, loads: Loads): string[] {
  const read = loads.read.get(server.id);
  if (read === undefined) return loads.reading ? [say(intl, "infra.load.reading")] : [];
  return "sentence" in read ? [say(intl, read.sentence)] : loadLines(intl, server, read);
}

function loadLines(intl: IntlShape, server: OpsServer, load: ServerLoad): string[] {
  const { until, measured } = load;
  const time = (seconds: number) => intl.formatTime(seconds * 1000, { timeStyle: "short" });
  const window = say(intl, "infra.load.until", {
    until: intl.formatDate(until * 1000, { dateStyle: "medium", timeStyle: "short" }),
  });
  if (measured == null) return [window, say(intl, noneSentence(server, until))];
  // Two digits that count, so a server that is almost idle shows no zero.
  const cores = (count: number) => intl.formatNumber(count, { maximumSignificantDigits: 2 });
  const from = measured.busiest_from;
  return [
    window,
    say(intl, "infra.load.cores", {
      cores: server.cores,
      average: cores(measured.average_cores),
      busiest: cores(measured.busiest_cores),
      from: time(from),
      to: time(from + HOUR),
    }),
    say(intl, "infra.load.sent", { amount: amount(intl, measured.sent_bytes) }),
    ...(measured.hours < HOURS
      ? [
          say(intl, server.created > until - HOURS * HOUR ? "infra.load.new" : "infra.load.gaps", {
            hours: measured.hours,
          }),
        ]
      : []),
    ...(server.status === "off" ? [say(intl, "infra.load.off")] : []),
  ];
}

/** Why there may be no number: only what the list says of the server. */
function noneSentence(server: OpsServer, until: number): AdminMessageId {
  if (server.created > until - HOUR) return "infra.load.none_new";
  return server.status === "off" ? "infra.load.none_off" : "infra.load.none";
}

/** `bytes` in the largest unit of which there is one, in three digits. */
function amount(intl: IntlShape, bytes: number): string {
  const [unit, size] =
    bytes >= 1e12
      ? (["terabyte", 1e12] as const)
      : bytes >= 1e9
        ? (["gigabyte", 1e9] as const)
        : (["megabyte", 1e6] as const);
  return intl.formatNumber(bytes / size, { style: "unit", unit, maximumSignificantDigits: 3 });
}

/** Why a server's load is not here. */
export interface LoadRefused {
  readonly sentence: InfraRefusal | "infra.load.server_not_found";
  /** Whether it is about this server alone, so that the next can be asked for. */
  readonly alone: boolean;
}

export function loadRefusedOf(error: ApiError): LoadRefused {
  if (error.kind === "problem" && knownCode(error, opsActionProblemCodes) === "server_not_found") {
    return { sentence: "infra.load.server_not_found", alone: true };
  }
  const sentence = infraRefusalOf(error);
  return { sentence, alone: sentence === "infra.refusal.provider_answer_unusable" };
}
