import { FootprintScreen } from "../footprint/FootprintScreen";
import { FootprintStore, usageReaderOf } from "../footprint/store";
import type { AccountApi } from "../session/controller";
import { useSession } from "../session/SessionProvider";

/**
 * Your footprint: what the signed-in account stored and what was served from
 * it, per day, with a sum. Signed in only.
 */
export default function FootprintRoute() {
  const { state } = useSession();
  if (state.status !== "signed_in") return null;
  return <FootprintScreen store={footprintStoreOf(state.api)} />;
}

const stores = new WeakMap<AccountApi, FootprintStore>();

function footprintStoreOf(api: AccountApi): FootprintStore {
  let store = stores.get(api);
  if (store === undefined) {
    store = new FootprintStore(usageReaderOf(api));
    stores.set(api, store);
  }
  return store;
}
