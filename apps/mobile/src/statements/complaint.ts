// A complaint against the decision of one statement of reasons (moderation
// protocol section 8.1), and what the list of statements makes of the
// hub's answer.

import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import type { PagedList } from "../state/pagedList";
import type { StatementEntry } from "./read";

/**
 * Sends the complaint and, once the hub took it, marks the statement
 * lodged in the list from the confirmation, which carries what a read of
 * the statements would say (section 8.2). The list stays the one owner of
 * the statement's state; the text goes to the hub and nowhere else.
 */
export async function lodgeComplaint(
  api: AccountApi,
  list: PagedList<StatementEntry>,
  caseId: string,
  explanation: string,
): Promise<Outcome<null>> {
  const answer = await api.lodgeComplaint(caseId, explanation);
  if (!answer.ok) return answer;
  const { complaint_id, received_at } = answer.value;
  list.update(caseId, (entry) => ({
    ...entry,
    statement: {
      ...entry.statement,
      complaint: { state: "lodged", complaint_id, lodged_at: received_at },
    },
  }));
  return { ok: true, value: null };
}

/**
 * Whether the hub may hold the complaint although no confirmation came:
 * the request may have reached it before the connection or the hub
 * failed. The hub answers a repeat with the first complaint, so sending
 * again is safe.
 */
export function mayHoldComplaint(problem: Problem): boolean {
  return problem.kind === "unreachable" || problem.kind === "server";
}
