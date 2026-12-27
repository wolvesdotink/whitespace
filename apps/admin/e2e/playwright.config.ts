// The admin app's browser test: its export in Chromium against a real test
// hub, through the harness of apps/mobile/e2e (see fixtures.ts here).

import { availableParallelism } from "node:os";
import { join } from "node:path";
import { defineConfig } from "@playwright/test";

const { CI } = process.env;
const ci = CI !== undefined && CI !== "";
const output = join(__dirname, "output");

export default defineConfig({
  testDir: ".",
  testMatch: "**/*.e2e.ts",
  outputDir: join(output, "results"),
  // Shorter than the CI step's limit, so Playwright writes its report first.
  globalTimeout: ci ? 12 * 60_000 : 0,
  forbidOnly: ci,
  retries: 0,
  // Each worker has a hub, a service and an export of its own, and no test needs another.
  fullyParallel: true,
  // Each worker runs a hub, an ops service and a browser: 2 on 4-core runners, up to 4 on 8-core runners.
  workers: ci ? Math.max(2, Math.min(4, Math.floor(availableParallelism() / 2))) : 2,
  // The longest test walks each of its steps in two schemes and took 72 s on a loaded machine.
  timeout: 240_000,
  expect: { timeout: 10_000 },
  reporter: [["list"], ["html", { open: "never", outputFolder: join(output, "report") }]],
  use: {
    browserName: "chromium",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    serviceWorkers: "block",
    locale: "en-GB",
    timezoneId: "UTC",
    colorScheme: "light",
    // Desk first; each step is also checked at 360 wide.
    viewport: { width: 1280, height: 800 },
    launchOptions: {
      // As in apps/mobile/e2e/playwright.config.ts: no UDP past the gate,
      // and no host name resolves but 127.0.0.1.
      args: [
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      ],
    },
  },
});
