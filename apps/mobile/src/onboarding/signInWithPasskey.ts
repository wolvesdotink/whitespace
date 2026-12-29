import { MESSAGES_OFFERED } from "../messages/offered";
import type { SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * Signs in with a passkey, from the press of a button.
 */
export async function signInWithPasskey(
  actions: Pick<SessionController, "signInWithPasskey" | "getState">,
): Promise<void> {
  await actions.signInWithPasskey();
  sayLeftBehind(actions);
}

/** Without the words, the messages are where they were: the page of the conversations says so. */
export function sayLeftBehind(actions: Pick<SessionController, "getState">): void {
  const state = actions.getState();
  if (MESSAGES_OFFERED && state.status === "signed_in") {
    storesFor(state.api).conversations.backup.leftBehind();
  }
}
