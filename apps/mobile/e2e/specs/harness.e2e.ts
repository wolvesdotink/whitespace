// The harness's own parts, without a browser: what its server answers to
// paths a browser would not normally send, and whom its run lock names.

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "../fixtures";
import { startTimeOf, tryLock } from "../harness/lock";
import { outputDir } from "../harness/paths";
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

test("a lock whose process id names a process with another start time is taken over", async () => {
  test.skip(startTimeOf(process.pid) === null, "No /proc here, so the lock keeps no start time");
  const path = join(dir, "run.lock");
  mkdirSync(path);
  writeFileSync(join(path, "pid"), `${process.pid} 1`);
  const taken = tryLock(path);
  expect("release" in taken, "the lock was taken over").toBe(true);
});
