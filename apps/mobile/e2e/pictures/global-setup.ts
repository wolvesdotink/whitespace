import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { exportWeb, holdsFixtures } from "../harness/export";
import { holdUntilExit } from "../harness/lock";
import { outputDir, runLock } from "../harness/paths";
import { serveApp } from "../harness/server";

export default async function globalSetup(): Promise<() => Promise<void>> {
  mkdirSync(outputDir, { recursive: true });
  holdUntilExit(runLock);
  const dir = join(outputDir, "pictures", "build");
  rmSync(dir, { recursive: true, force: true });
  await exportWeb(dir, { WS_PICTURES: "1" });
  // The browser suite refuses a build of the app that holds them. Here they
  // show that the search still finds them.
  if (!holdsFixtures(dir)) throw new Error(`The build in ${dir} does not hold the fixtures.`);
  const server = await serveApp(dir, null);
  Object.assign(process.env, { WS_PICTURES_URL: server.url });
  return () => server.close();
}
