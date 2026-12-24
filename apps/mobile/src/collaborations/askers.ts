import { managesPage } from "../members/api";
import { VOICES_OFFERED } from "../members/offered";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";

/** One that can ask: the account, with `null`, or an organisation it acts for. */
export type Asker = { readonly organisation: string | null; readonly name: string | null };

/**
 * For whom the account can ask `other` to work together: itself first, then
 * the organisations it is an owner or admin of. Most accounts take requests
 * from verified organisations alone, so who may ask for one has to find the
 * way here as well.
 */
export async function askersOf(api: AccountApi, other: string): Promise<Outcome<readonly Asker[]>> {
  const { organisations } = storesFor(api);
  if (VOICES_OFFERED) {
    await organisations.load();
    let list = organisations.getSnapshot();
    if (list.first.kind === "error") return { ok: false, problem: list.first.problem };
    // Every page. A refresh that runs meanwhile holds `loadMore` back, so not beside one.
    while (list.more.kind === "idle" && !list.refreshing) {
      await organisations.loadMore();
      list = organisations.getSnapshot();
    }
  }
  const askers: readonly Asker[] = [
    { organisation: null, name: null },
    ...organisations
      .getSnapshot()
      .items.filter((entry) => VOICES_OFFERED && managesPage(entry))
      .map(({ id, name }) => ({ organisation: id, name })),
  ];
  const answers = await Promise.all(
    askers.map(({ organisation }) => api.collaborations.of(organisation).readMayAsk(other)),
  );
  // An organisation without an account of its own is refused, and cannot ask.
  const own = answers[0];
  if (own?.ok === false) return own;
  return { ok: true, value: askers.filter((_, at) => answers[at]?.ok && answers[at].value) };
}
