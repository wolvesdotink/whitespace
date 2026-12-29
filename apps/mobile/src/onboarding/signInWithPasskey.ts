import type { KeyFrom } from "@whitespace/crypto";
import { MESSAGES_OFFERED } from "../messages/offered";
import type { KeyFileApi } from "../passkeys/passkeys";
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
  await actions.signInWithPasskey((used) => bringBack(actions, used));
}

/** `signInWithPasskey` with the key file that `choose` opens. */
export async function signInWithKeyFile(
  actions: Pick<SessionController, "signInWithKeyFile" | "getState">,
  choose: KeyFileApi["open"],
): Promise<void> {
  await actions.signInWithKeyFile(choose, (used) => bringBack(actions, used));
}

async function bringBack(
  actions: Pick<SessionController, "getState">,
  used: Exclude<KeyFrom, string>,
): Promise<void> {
  const state = actions.getState();
  if (MESSAGES_OFFERED && state.status === "signed_in") {
    const { backup } = storesFor(state.api).conversations;
    const problem = await backup.restore(used);
    if (problem !== null) backup.missed(problem);
  }
}
