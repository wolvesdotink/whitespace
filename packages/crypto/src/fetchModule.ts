// Fetches a WebAssembly module that the web build serves as a file of its own.

import { once } from "./once.ts";

/**
 * Gives the module at `address`, which the first call fetches and compiles
 * while it arrives. Later calls share it, and one after a failure asks again.
 * The module holds the checks of signatures, so it comes from the origin of
 * the page alone: `same-origin` also refuses a redirect to another one.
 */
export const fetchModule = (address: string): (() => Promise<WebAssembly.Module>) =>
  once(async () => WebAssembly.compileStreaming(fetch(address, { mode: "same-origin" })));
