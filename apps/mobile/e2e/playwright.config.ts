// The browser suite: the exported web build in a real browser, against a
// real test hub. See README.md in this folder.

import { join } from "node:path";
import { defineConfig } from "@playwright/test";
import { heldByAnother, secondRun } from "./harness/lock";
import { outputDir, resultsDir, runLock } from "./harness/paths";

const { CI } = process.env;
const ci = CI !== undefined && CI !== "";

// Playwright empties `outputDir` after it reads this file and before global
// setup takes the run lock. A second run in this checkout must stop here,
// or it deletes the traces the first run is writing. The processes a run
// starts read this file too, while their parent holds the lock, and pass.
const owner = heldByAnother(runLock);
if (owner !== false) throw secondRun(owner);

export default defineConfig({
  testDir: "./specs",
  testMatch: "**/*.e2e.ts",
  outputDir: resultsDir,
  globalSetup: "./global-setup.ts",
  // Shorter than the CI step's 20 minutes, so Playwright stops the run and
  // writes its report before the step is killed. The slower half of the
  // suite takes 9 to 12 minutes on CI's runners, by how fast the runner is.
  globalTimeout: ci ? 18 * 60_000 : 0,
  fullyParallel: true,
  forbidOnly: ci,
  // A spec that passes only on a second try is a failure.
  retries: 0,
  workers: ci ? 3 : 4,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  reporter: [["list"], ["html", { open: "never", outputFolder: join(outputDir, "report") }]],
  use: {
    browserName: "chromium",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    serviceWorkers: "block",
    locale: "en-GB",
    timezoneId: "UTC",
    colorScheme: "light",
    launchOptions: {
      // What the gate in fixtures.ts cannot see: WebRTC sends no UDP, since
      // the gate is no UDP proxy, and Chromium resolves no host name but
      // 127.0.0.1, so a DNS prefetch asks no server.
      args: [
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      ],
    },
  },
  projects: [
    {
      name: "phone",
      use: {
        viewport: { width: 360, height: 780 },
        deviceScaleFactor: 2,
        isMobile: true,
        hasTouch: true,
      },
    },
    {
      // The flows that lay out differently on a wide window. Tag a test
      // `@desktop` to run it here too.
      name: "desktop",
      grep: /@desktop/,
      use: { viewport: { width: 1280, height: 800 } },
    },
  ],
});
