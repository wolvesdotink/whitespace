// Takes the probe's lock as `global-setup.ts` takes the run lock.

import { holdUntilExit } from "../lock";
import { probeLock } from "./paths";

export default function setup(): void {
  holdUntilExit(probeLock());
}
