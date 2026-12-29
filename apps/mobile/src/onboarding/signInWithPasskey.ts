import { MESSAGES_OFFERED } from "../messages/offered";
import type { SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * Signs in with a passkey, from the press of a button. The same touch brings
 * the messages back from a backup. If the key does not open for that, the page
 * of the messages says why and offers another touch.
 */
export async function signInWithPasskey(
  actions: Pick<SessionController, "signInWithPasskey" | "getState">,
): Promise<void> {
  await actions.signInWithPasskey(async (used) => {
    const state = actions.getState();
    if (MESSAGES_OFFERED && state.status === "signed_in") {
      const { backup } = storesFor(state.api).conversations;
      const problem = await backup.restore(used);
      if (problem !== null) backup.missed(problem);
    }
  });
}
