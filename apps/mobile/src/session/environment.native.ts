// iOS and Android: Hermes has no WebAssembly, and the native binding of the
// client core does not exist yet (packages/crypto README, "The native
// binding"). This build holds no account there, and says so. The binding
// will return an available environment from here, with the same interface.

import type { SessionEnvironment } from "./environment-types";

export function defaultEnvironment(): SessionEnvironment {
  return { kind: "unavailable", reason: "native_binding" };
}
