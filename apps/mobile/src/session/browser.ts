// What a browser lacks to hold an account, for the session and for what the
// app asks for ahead of it (src/ahead.ts).

/**
 * A module of one function that takes an `externref`, as the client core has
 * them: the newest thing the core needs of a browser.
 */
const NEWEST_NEED = Uint8Array.from([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 1, 111, 0, 3, 2, 1, 0, 10, 4, 1, 2, 0, 11,
]);

/**
 * Whether this browser can start the client core. One that does not know the
 * policy's `'wasm-unsafe-eval'`, as Safari before 16, reads the module and
 * refuses to start it.
 */
function startsModules(): boolean {
  try {
    return new WebAssembly.Instance(new WebAssembly.Module(NEWEST_NEED)) !== null;
  } catch {
    return false;
  }
}

/** Why this browser can hold no account, or `null` if it can. */
export function whyNoAccount(): "no_webassembly" | "old_browser" | "no_storage" | null {
  if (typeof WebAssembly === "undefined") return "no_webassembly";
  if (!startsModules()) return "old_browser";
  if (typeof indexedDB === "undefined") return "no_storage";
  try {
    // A browser that blocks all cookies throws at the name alone, and opens no IndexedDB either.
    void globalThis.localStorage;
  } catch {
    return "no_storage";
  }
  return null;
}
