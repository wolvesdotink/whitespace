// What shows and plays a recording in a browser: the element of the page.

import type { Placed } from "./kept";

export { attach } from "@whitespace/crypto/feed";
export { Player } from "@whitespace/ui/player";

/** Whether this build plays videos and sounds. */
export const PLAYS = true;

/** Gives a video of this device an address in this page, until `remove`. */
export async function placed(bytes: Uint8Array): Promise<Placed> {
  const address = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "video/mp4" }));
  return { address, remove: () => URL.revokeObjectURL(address) };
}
