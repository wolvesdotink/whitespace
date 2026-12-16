// Writes, as the last thing a run does before its process exits, which
// process holds the probe's lock: Playwright calls `onExit` after every
// reporter wrote its report and after global teardown.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Reporter } from "@playwright/test/reporter";
import { probeLock, probeReport } from "./paths";

export default class ProbeReporter implements Reporter {
  async onExit(): Promise<void> {
    let holder = "none";
    try {
      holder = readFileSync(join(probeLock(), "pid"), "utf8").split(" ")[0] ?? "none";
    } catch {
      // No lock: `none`.
    }
    writeFileSync(
      probeReport(),
      JSON.stringify({ runner: process.pid, holder: Number(holder) || null }),
    );
  }
}
