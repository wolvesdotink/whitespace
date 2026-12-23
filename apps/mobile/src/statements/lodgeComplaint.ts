// A complaint against a decision (moderation protocol section 8.1), by the
// author of a statement or by a reporter, and what the list that shows the
// decision makes of the hub's answer.

import type { ComplaintReceived, Outcome, Statement } from "../session/controller";

/** Where a complaint stands in a statement and in a decided report alike (section 8.2). */
export type ComplaintState = Statement["complaint"];

export type LodgedComplaint = Extract<ComplaintState, { state: "lodged" }>;

/** Sends the text of a complaint against one decision to the hub. */
export type Lodge = (explanation: string) => Promise<Outcome<ComplaintReceived>>;

/**
 * Sends the complaint and, once the hub took it, hands `lodged` the state
 * a read would now say, from the confirmation (section 8.2). The list that
 * shows the decision stays the one owner of its state; the text goes to
 * the hub and nowhere else.
 */
export async function lodgeComplaint(
  lodge: Lodge,
  explanation: string,
  lodged: (complaint: LodgedComplaint) => void,
): Promise<Outcome<null>> {
  const answer = await lodge(explanation);
  if (!answer.ok) return answer;
  const { complaint_id, received_at } = answer.value;
  lodged({ state: "lodged", complaint_id, lodged_at: received_at });
  return { ok: true, value: null };
}
