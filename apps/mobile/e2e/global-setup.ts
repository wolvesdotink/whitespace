// Takes the run lock of this checkout, starts the stack every spec shares
// unless it asks for one of its own, and hands its address to the workers
// through the environment.

import { mkdirSync, rmSync } from "node:fs";
import { secondRun, tryLock } from "./harness/lock";
import { buildsDir, outputDir, runLock, screensDir } from "./harness/paths";
import { startStack } from "./harness/stack";

export default async function globalSetup(): Promise<() => Promise<void>> {
  mkdirSync(outputDir, { recursive: true });
  const taken = tryLock(runLock);
  if (!("release" in taken)) throw secondRun(taken.owner);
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
