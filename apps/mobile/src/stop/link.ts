import { type ApiError, type components, createApiClient } from "@whitespace/api-client";
import type { Outcome } from "../session/controller";
import { problemOf } from "../session/problems";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";

export type Recovery = components["schemas"]["RecoveryView"] & {
  /** The account's. One without a profile has none. */
  readonly handle: string | null;
};

function hub() {
  const baseUrl = publicHubUrl();
  return baseUrl === null ? null : createApiClient({ baseUrl, fetch: timedFetch() });
}

const NO_HUB = { ok: false, problem: { kind: "unexpected" } } as const;

function refused(error: ApiError): Outcome<null> {
  return error.kind === "problem" && error.is("recovery_over")
    ? { ok: true, value: null }
    : { ok: false, problem: problemOf(error) };
}

/** What the link with `token` can stop, or null when nothing runs for it. Stops nothing. */
export async function readStopLink(token: string): Promise<Outcome<Recovery | null>> {
  const answer = await hub()?.post("/identity/recovery-links", { body: { token } });
  if (answer === undefined) return NO_HUB;
  if (!answer.ok) return refused(answer.error);
  // Nobody reads that nothing runs because an answer was not the hub's.
  const found: Partial<typeof answer.data> | null = answer.data;
  const recovery = found?.recovery;
  return Number.isFinite(recovery?.started_at) && Number.isFinite(recovery?.opens_at) && recovery
    ? { ok: true, value: { ...recovery, handle: found?.handle ?? null } }
    : { ok: false, problem: { kind: "server" } };
}

/** Stops it. Null when nothing runs for the link, also after an answer that got lost. */
export async function stopByLink(token: string): Promise<Outcome<"stopped" | null>> {
  const answer = await hub()?.post("/identity/recovery-links/stop", { body: { token } });
  if (answer === undefined) return NO_HUB;
  return answer.ok ? { ok: true, value: "stopped" } : refused(answer.error);
}
