// Loads the messenger, a WebAssembly module of its own.

import type { OpenMessenger } from "./core.ts";
import { messengerModule } from "./modules.ts";
import { once } from "./once.ts";

/** Loads what opens the conversations of a session. It can fail as a script or a module that does not arrive. */
export const loadMessenger = once(async (): Promise<OpenMessenger> => {
  // Side by side, so that the module does not wait for the script.
  const [{ default: init, Messenger }, module] = await Promise.all([
    import("./generated/messenger.js"),
    messengerModule(),
  ]);
  await init({ module_or_path: module });
  return (session, names, values, now) => {
    const keys = session.messengerKeys(names.length === 0, now);
    try {
      // The view names memory of the session's module. The glue copies it
      // straight into that of the messenger, so no JavaScript array holds the keys.
      return new Messenger(session.account(), names, values, keys.view());
    } finally {
      keys.free();
    }
  };
});
