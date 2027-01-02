import { coreModule } from "@whitespace/crypto/core-module";

// `loadCrypto` joins this load, or tries again if it failed.
void coreModule().catch(() => undefined);
