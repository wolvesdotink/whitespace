// Loads the messenger, a WebAssembly module of its own.

import { fromHex } from "./bytes.ts";
import type { OpenMessenger } from "./core.ts";
import { once } from "./once.ts";

/** Loads what opens the conversations of a session. It can fail as a script that does not arrive. */
export const loadMessenger = once(async (): Promise<OpenMessenger> => {
  const { init, Messenger, wasmHex } = await import("./messengerModule.ts");
  await init({ module_or_path: await WebAssembly.compile(fromHex(wasmHex)) });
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
