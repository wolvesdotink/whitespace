// Takes the run lock of this checkout until this process exits, starts the
// stack every spec shares unless it asks for one of its own, and hands its
// address to the workers through the environment.

import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import type { FullConfig } from "@playwright/test";
import { holdUntilExit } from "./harness/lock";
import { buildsDir, outputDir, runLock, screensDir } from "./harness/paths";
import { freePorts, startStack } from "./harness/stack";

export default async function globalSetup({ workers }: FullConfig): Promise<() => Promise<void>> {
  mkdirSync(outputDir, { recursive: true });
  holdUntilExit(runLock);
  rmSync(screensDir, { recursive: true, force: true });
  rmSync(buildsDir, { recursive: true, force: true });
  const stack = await startStack({
    hubEnv: { WS_API_LEGAL_TEXTS_DIR: join(__dirname, "support", "legal-texts") },
  });
  Object.assign(process.env, {
    WS_E2E_HUB_PORTS: `${await freePorts(workers)}`,
    WS_E2E_APP_URL: stack.url,
    WS_E2E_HUB_URL: stack.hubUrl,
    WS_E2E_CORE_CHUNK: stack.coreChunk,
    WS_E2E_MESSENGER_CHUNK: stack.messengerChunk,
    WS_E2E_HUB_ROOT_KEY: stack.hubRootKey,
  });
  // The lock outlives the stack: Playwright writes the report after global
  // teardown, into the folder the lock guards.
  return () => stack.stop();
}
