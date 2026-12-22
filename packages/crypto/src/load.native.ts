// `loadCrypto` of the iOS and Android builds: the native module, since Hermes
// has no WebAssembly. The field "react-native" of package.json puts this file
// in the place of load.ts, so a phone's bundle leaves the WebAssembly out.

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import { type WhitespaceCrypto, wrapModule } from "./core.ts";
import { nativeModule } from "./nativeModule.ts";

let loaded: WhitespaceCrypto | undefined;

export async function loadCrypto(): Promise<WhitespaceCrypto> {
  loaded ??= wrapModule(nativeModule, null);
  return loaded;
}
