// Takes the run lock of this checkout, starts the stack every spec shares
// unless it asks for one of its own, and hands its address to the workers
// through the environment.

import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tryLock } from "./harness/lock";
import { buildsDir, outputDir, screensDir } from "./harness/paths";
import { startStack } from "./harness/stack";

export default async function globalSetup(): Promise<() => Promise<void>> {
  mkdirSync(outputDir, { recursive: true });
  const taken = tryLock(join(outputDir, "run.lock"));
  if (!("release" in taken)) {
    throw new Error(
      `Another run of the browser suite${taken.owner === null ? "" : ` (process ${taken.owner})`} ` +
        "uses e2e/output in this checkout, and this run would delete its builds and screenshots. " +
        "Wait for it to end, or run the second suite from another checkout.",
    );
  }
  try {
    rmSync(screensDir, { recursive: true, force: true });
    rmSync(buildsDir, { recursive: true, force: true });
    const stack = await startStack();
    Object.assign(process.env, {
      WS_E2E_APP_URL: stack.url,
      WS_E2E_HUB_URL: stack.hubUrl,
      WS_E2E_CORE_CHUNK: stack.coreChunk,
    });
    return async () => {
      try {
        await stack.stop();
      } finally {
        taken.release();
      }
    };
  } catch (error) {
    taken.release();
    throw error;
  }
}
