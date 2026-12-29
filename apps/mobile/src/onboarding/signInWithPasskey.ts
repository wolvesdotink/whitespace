import { MESSAGES_OFFERED } from "../messages/offered";
import type { SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * Signs in with a passkey, from the press of a button. The messages do not
 * come along yet, so the page of the conversations then says where they are.
 */
export async function signInWithPasskey(
  actions: Pick<SessionController, "signInWithPasskey" | "getState">,
): Promise<void> {
  await actions.signInWithPasskey();
  const state = actions.getState();
  if (MESSAGES_OFFERED && state.status === "signed_in") {
    storesFor(state.api).conversations.backup.leftBehind();
  }
}
