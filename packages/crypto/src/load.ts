// Loads the WebAssembly module once per JavaScript realm.

import { type WhitespaceCrypto, wrapModule } from "./core.ts";
import * as glue from "./generated/ws_ffi.js";
import { coreModule } from "./modules.ts";
import { once } from "./once.ts";

/**
 * Loads the client core. Calls share the pending or successful load
 * promise, and a subsequent call retries after a failure.
 */
export const loadCrypto = once(async (): Promise<WhitespaceCrypto> => {
  if (typeof WebAssembly === "undefined") {
    // Hermes, the React Native engine, has no WebAssembly. The app's native
    // modules take this package's place there (see the README).
    throw new Error("this platform has no WebAssembly");
  }
  const compiled = await coreModule();
  await glue.default({ module_or_path: compiled });
  return wrapModule(glue, compiled);
});
