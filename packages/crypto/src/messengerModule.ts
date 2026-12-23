// The WebAssembly module of the messenger, three times the size of the other
// one. Only the dynamic import of loadMessenger.ts names this file, so a
// bundler makes it a chunk that loads with the first conversation.

export { default as init, Messenger } from "./generated/messenger.js";
export { wasmBase64 } from "./generated/messengerWasm.ts";
