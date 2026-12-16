// The harness's own parts, without a browser: what its server answers to
// paths a browser would not normally send, and whom its run lock names.

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "../fixtures";
import { heldByAnother, startTimeOf, tryLock } from "../harness/lock";
import { appDir, outputDir, runLock } from "../harness/paths";
import { type AppServer, serveApp } from "../harness/server";

let dir = "";
let server: AppServer | null = null;

test.beforeEach(async () => {
  mkdirSync(outputDir, { recursive: true });
  dir = mkdtempSync(join(outputDir, "harness-"));
});

test.afterEach(async () => {
  await server?.close();
  server = null;
  rmSync(dir, { recursive: true, force: true });
});

async function status(path: string): Promise<number> {
  if (server === null) throw new Error("No server");
  const answer = await fetch(`${server.url}${path}`);
  await answer.arrayBuffer();
  return answer.status;
}

test("answers a path that is not valid percent-encoding with 400 and keeps serving", async () => {
  writeFileSync(join(dir, "index.html"), "<!DOCTYPE html>");
  server = await serveApp(dir, null);
  expect(await status("/%E0%A4%A")).toBe(400);
  expect(await status("/")).toBe(200);
});

test("answers a missing index.html with 500 and keeps serving", async () => {
  writeFileSync(join(dir, "app.js"), "");
  server = await serveApp(dir, null);
  expect(await status("/")).toBe(500);
  expect(await status("/app.js")).toBe(200);
});

test("answers a missing file with an extension with 404, and a route with index.html", async () => {
  writeFileSync(join(dir, "index.html"), "<!DOCTYPE html>");
  server = await serveApp(dir, null);
  expect(await status("/_expo/static/js/web/gone.js")).toBe(404);
  expect(await status("/favicon.ico")).toBe(404);
  expect(await status("/edit-profile")).toBe(200);
  expect(await status("/..%2f..%2fpackage.json")).toBe(404);
});

test("a lock whose owner runs names it, also without a start time", async () => {
  const path = join(dir, "run.lock");
  const taken = tryLock(path);
  if (!("release" in taken)) throw new Error("The lock was not free");
  expect(tryLock(path)).toEqual({ owner: process.pid });
  writeFileSync(join(path, "pid"), `${process.pid}`);
  expect(tryLock(path)).toEqual({ owner: process.pid });
  taken.release();
});

test("a lock whose owner stopped before it wrote its id is taken over once it is old", async () => {
  const path = join(dir, "run.lock");
  mkdirSync(path);
  // Just made: the owner may be about to write its id.
  expect(tryLock(path)).toEqual({ owner: null });
  // check-allow(test-clock): the lock compares the folder's age with the system clock.
  const then = new Date(Date.now() - 60_000);
  utimesSync(path, then, then);
  expect("release" in tryLock(path), "the lock was taken over").toBe(true);
});

test("a second run in this checkout stops before Playwright empties the first run's results", async () => {
  // This run holds the run lock. Playwright empties `results/` right after
  // it reads the configuration, so the second run must stop while reading
  // it. `--list` reads the configuration and runs nothing. The second run
  // starts as one from a terminal does, without this worker's variables.
  const { TEST_WORKER_INDEX: _, TEST_PARALLEL_INDEX: __, ...env } = process.env;
  const second = spawnSync(
    process.execPath,
    [
      require.resolve("@playwright/test/cli"),
      "test",
      "--config",
      "e2e/playwright.config.ts",
      "--list",
    ],
    { cwd: appDir, env, encoding: "utf8", timeout: 30_000 },
  );
  expect(`${second.stdout}${second.stderr}`).toContain("Another run of the browser suite");
  expect(second.status).not.toBe(0);
});

test("the processes a run starts pass the check that stops a second run", async () => {
  // This worker is a child of the process that holds the run lock, as is
  // the process that loads the tests in UI mode and for an editor.
  expect(heldByAnother(runLock)).toBe(false);
});

test("a lock whose process id names a process with another start time is taken over", async () => {
  test.skip(startTimeOf(process.pid) === null, "No /proc here, so the lock keeps no start time");
  const path = join(dir, "run.lock");
  mkdirSync(path);
  writeFileSync(join(path, "pid"), `${process.pid} 1`);
  const taken = tryLock(path);
  expect("release" in taken, "the lock was taken over").toBe(true);
});
