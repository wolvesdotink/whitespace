// The WebAssembly modules of the client core and of the messenger in a browser:
// files of our own origin, under names with their hash. package.json puts this
// file in the place of modules.ts in a web build.

/// <reference path="./wasm.d.ts" />
import { fetchModule } from "./fetchModule.ts";
import messenger from "./generated/messenger.wasm";
import core from "./generated/ws_ffi.wasm";

export const coreModule = fetchModule(core);
export const messengerModule = fetchModule(messenger);
