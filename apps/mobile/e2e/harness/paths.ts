// Where the harness reads and writes. Everything it writes goes under
// `e2e/output/`, which git ignores.

import { join } from "node:path";

/** `apps/mobile`. */
export const appDir = join(__dirname, "..", "..");
/** Everything the suite writes. */
export const outputDir = join(appDir, "e2e", "output");
/** One exported web build for each hub address and what the app offers. */
export const buildsDir = join(outputDir, "builds");
/** The screenshots of every screen the specs reach. */
export const screensDir = join(outputDir, "screens");
/** The lock of the one run this checkout allows at a time. */
export const runLock = join(outputDir, "run.lock");
/** Playwright's own output: traces, videos and failure screenshots. */
export const resultsDir = join(outputDir, "results");
