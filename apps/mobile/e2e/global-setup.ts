// Starts the stack every spec shares unless it asks for a hub of its own,
// and hands its address to the workers through the environment.

import { rmSync } from "node:fs";
import { buildsDir, screensDir } from "./harness/paths";
import { startStack } from "./harness/stack";

export default async function globalSetup(): Promise<() => Promise<void>> {
  rmSync(screensDir, { recursive: true, force: true });
  rmSync(buildsDir, { recursive: true, force: true });
  const stack = await startStack();
  Object.assign(process.env, { WS_E2E_APP_URL: stack.url, WS_E2E_CORE_CHUNK: stack.coreChunk });
  return () => stack.stop();
}
