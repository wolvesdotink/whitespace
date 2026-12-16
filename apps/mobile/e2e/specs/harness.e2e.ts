// The harness's own server, without a browser: what it answers to paths a
// browser would not normally send.

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "../fixtures";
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
