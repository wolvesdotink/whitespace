// The WebAssembly modules of the client core and of the messenger in Node, from
// the disk: for the tests and the proof of a release. A browser fetches them,
// see modules.web.ts.

import { once } from "./once.ts";
import readGenerated from "./readGenerated.cjs";

const readModule = (name: string) => once(() => WebAssembly.compile(readGenerated(name)));

export const coreModule = readModule("ws_ffi.wasm");
export const messengerModule = readModule("messenger.wasm");
