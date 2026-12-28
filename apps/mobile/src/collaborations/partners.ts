import type { AccountApi, Outcome } from "../session/controller";
import type { Page } from "../state/pagedList";
import type { Partnership } from "./api";
import { isMonthOver } from "./parts";
import { sidesOf } from "./requests";

/** A partnership for which the account publishes: the id of its request, and the name of who pays. */
export type OwnPartnership = { readonly id: string; readonly name: string };

/** Whether what is published now counts for it, as the hub decides it. */
function countsNow({ state, months: [newest] }: Partnership): boolean {
  if (state === "waiting") return newest !== undefined && !isMonthOver(newest);
  return state === "running" || state === "ending";
}

/** The partnerships for which a post or a story of the account counts now. */
export async function readOwnPartnerships(api: AccountApi): Promise<Outcome<Page<OwnPartnership>>> {
  const paid = await api.collaborations.readPaidPartnerships();
  if (!paid.ok) return paid;
  const [now, payers] = await Promise.all([
    Promise.all(paid.value.map(({ request }) => api.collaborations.readPartnership(request))),
    sidesOf(
      api,
      paid.value.map(({ payer }) => ({ account: payer, isOrganisation: true })),
    ),
  ]);
  const items: OwnPartnership[] = [];
  for (const [at, { request, payer }] of paid.value.entries()) {
    const answer = now[at];
    // Both signed terms of another kind meanwhile, or one of them left.
    if (answer?.ok === false && answer.problem.kind !== "collaboration") return answer;
    const name = payers.get(payer)?.page?.name;
    if (answer?.ok && countsNow(answer.value) && name != null) items.push({ id: request, name });
  }
  return { ok: true, value: { items, nextCursor: null } };
}
