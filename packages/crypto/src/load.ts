// Loads the WebAssembly module once per JavaScript realm.

import { fromBase64 } from "./bytes.ts";
import { type WhitespaceCrypto, wrapModule } from "./core.ts";
import { wasmBase64 } from "./generated/wasm.ts";
import * as glue from "./generated/ws_ffi.js";

let loading: Promise<WhitespaceCrypto> | undefined;

async function instantiate(): Promise<WhitespaceCrypto> {
  if (typeof WebAssembly === "undefined") {
    // Hermes, the React Native engine, has no WebAssembly. The app's native
    // modules take this package's place there (see the README).
    throw new Error("this platform has no WebAssembly");
  }
  // The module is embedded in this package, so loading fetches nothing.
  await glue.default({ module_or_path: fromBase64(wasmBase64) });
  return wrapModule(glue);
}

/**
 * Loads the client core. The first call compiles the module, and every
 * later call returns the same promise. If loading fails, the next call
 * tries again.
 */
export function loadCrypto(): Promise<WhitespaceCrypto> {
  if (loading === undefined) {
    const attempt = instantiate();
    loading = attempt;
    attempt.catch(() => {
      if (loading === attempt) loading = undefined;
    });
  }
  return loading;
}
