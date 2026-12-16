// A small configuration that `specs/harness.e2e.ts` runs as a child, to
// prove how the run lock behaves in a run from the terminal and in an
// editor's test server without starting a second stack. It checks and
// takes its lock with the code `playwright.config.ts` and `global-setup.ts`
// use, at the path in `WS_E2E_PROBE_LOCK`.

import { defineConfig } from "@playwright/test";
import { heldByAnother, secondRun } from "../lock";
import { probeLock } from "./paths";

const owner = heldByAnother(probeLock());
if (owner !== false) throw secondRun(owner);

export default defineConfig({
  testDir: ".",
  testMatch: "*.probe.ts",
  outputDir: `${probeLock()}-results`,
  globalSetup: "./setup.ts",
  retries: 0,
  workers: 1,
  reporter: [["./reporter.ts"]],
});
