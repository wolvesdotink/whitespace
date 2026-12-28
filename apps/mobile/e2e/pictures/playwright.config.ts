// The comparison of pictures: the app's screens over worst-case content, in
// a build of their own, without a hub. See "The comparison of pictures" in
// ../README.md.

import { join } from "node:path";
import { defineConfig } from "@playwright/test";
import { heldByAnother, secondRun } from "../harness/lock";
import { outputDir, runLock } from "../harness/paths";

const { CI } = process.env;

const owner = heldByAnother(runLock);
if (owner !== false) throw secondRun(owner);

if (process.platform !== "linux" || process.arch !== "x64") {
  throw new Error(
    "The baselines are drawn by Chromium for Linux on x64. Another system draws letters in its own way, so every picture would differ. CI compares them.",
  );
}

export default defineConfig({
  testDir: ".",
  testMatch: "pictures.e2e.ts",
  outputDir: join(outputDir, "pictures", "results"),
  snapshotPathTemplate: "{testDir}/baselines/{arg}{ext}",
  globalSetup: "./global-setup.ts",
  forbidOnly: CI !== undefined && CI !== "",
  // A missing baseline fails and writes nothing: only the command that
  // renews them does.
  updateSnapshots: "none",
  retries: 0,
  workers: 1,
  reporter: [
    ["list"],
    ["html", { open: "never", outputFolder: join(outputDir, "pictures", "report") }],
  ],
  // No pixel may differ. A threshold of 0.005 forgives one of 255 steps of a
  // grey, which processors may round differently. Playwright's own 0.2 would
  // forgive a panel in another colour.
  expect: { toHaveScreenshot: { threshold: 0.005, maxDiffPixels: 0 } },
  use: {
    browserName: "chromium",
    serviceWorkers: "block",
    timezoneId: "UTC",
    launchOptions: {
      env: { ...process.env, FONTCONFIG_FILE: join(__dirname, "fonts.conf") },
      // No host name resolves, so no picture can come from elsewhere.
      args: ["--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"],
    },
  },
});
