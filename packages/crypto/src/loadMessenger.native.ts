// `loadMessenger` of the phone builds, whose one library holds the messenger.
// package.json puts this file in the place of loadMessenger.ts.

import type { OpenMessenger } from "./core.ts";
import { openMessenger } from "./nativeModule.ts";

export async function loadMessenger(): Promise<OpenMessenger> {
  return openMessenger;
}
