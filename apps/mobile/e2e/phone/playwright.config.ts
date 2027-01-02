// The flows on a phone. Playwright only runs them, one after the other, and
// writes the report: Maestro drives the app. See README.md in this folder.

import { join } from "node:path";
import { defineConfig } from "@playwright/test";
import { outputDir } from "../harness/paths";

const { CI, WS_PHONE } = process.env;

/** The flows that an iPhone can do. README.md says what the others need. */
const ON_IPHONE = ["sign-up", "sign-in", "sign-out", "pick-photo", "message"];

export default defineConfig({
  testDir: "./flows",
  testMatch: WS_PHONE === "ios" ? ON_IPHONE.map((flow) => `${flow}.phone.ts`) : "*.phone.ts",
  testIgnore: WS_PHONE === "ios" ? [] : "pick-photo.phone.ts",
  outputDir: join(outputDir, "phone", "results"),
  forbidOnly: CI !== undefined && CI !== "",
  // A flow that passes only on a second try is a failure.
  retries: 0,
  // There is one phone, and one port of the hub in the app.
  workers: 1,
  timeout: 10 * 60_000,
  // Shorter than the step of the workflow, so that the report is written.
  globalTimeout: 25 * 60_000,
  reporter: [
    ["list"],
    ["github"],
    ["html", { open: "never", outputFolder: join(outputDir, "phone", "report") }],
  ],
});
