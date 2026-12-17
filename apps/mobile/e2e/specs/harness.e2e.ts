// The harness's own parts, without a browser: what its server answers to
// paths a browser would not normally send, whom its run lock names, and
// how long a run, UI mode and an editor's test server hold it.

import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { createServer, get } from "node:http";
import type { AddressInfo, Socket } from "node:net";
import { join } from "node:path";
import { expect, test } from "../fixtures";
import { type Gate, openGate } from "../harness/gate";
import { heldByAnother, startTimeOf, tryLock } from "../harness/lock";
import { appDir, outputDir, runLock } from "../harness/paths";
import { type AppServer, serveApp } from "../harness/server";

let dir = "";
let server: AppServer | null = null;
// A child the test started; killed after the test, also after a timeout.
let child: ChildProcess | null = null;

test.beforeEach(async () => {
  mkdirSync(outputDir, { recursive: true });
  dir = mkdtempSync(join(outputDir, "harness-"));
});

test.afterEach(async () => {
  child?.kill();
  child = null;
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

/** The status of a `GET` of `url` sent through `gate`, on a new connection to the gate. */
function throughGate(gate: Gate, url: string): Promise<number> {
  const proxy = new URL(gate.url);
  return new Promise((resolve, reject) => {
    get({ host: proxy.hostname, port: proxy.port, path: url, agent: false }, (answer) => {
      answer.resume();
      answer.once("end", () => resolve(answer.statusCode ?? 0));
    }).once("error", reject);
  });
}

test("the gate loses no request to an origin that closes a connection it already answered on", async () => {
  // The origin answers the first request of a connection and closes the
  // connection when a second one arrives on it, as a server does whose idle
  // limit ends while that request is on its way.
  const answered = new WeakSet<Socket>();
  const origin = createServer((request, response) => {
    if (answered.has(request.socket)) {
      request.socket.destroy();
      return;
    }
    answered.add(request.socket);
    response.writeHead(204).end();
  });
  await new Promise<void>((resolve) => origin.listen(0, "127.0.0.1", resolve));
  const address: AddressInfo | string | null = origin.address();
  if (address === null || typeof address === "string") throw new Error("No port");
  const url = `http://127.0.0.1:${address.port}`;
  const gate = await openGate([url]);
  try {
    expect(await throughGate(gate, `${url}/first`)).toBe(204);
    expect(await throughGate(gate, `${url}/second`)).toBe(204);
  } finally {
    await gate.close();
    origin.closeAllConnections();
    await new Promise((resolve) => origin.close(resolve));
  }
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
  const then = new Date("2020-01-01T00:00:00Z");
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
  const said = `${second.stdout}${second.stderr}`;
  expect(said).toContain("Another run of the browser suite");
  // A person who left UI mode or an editor's test panel open learns that it holds the lock.
  expect(said).toContain("UI mode or an editor's test panel");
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

// A Playwright child that runs the probe configuration in `harness/probe/`,
// which takes a lock of its own in `dir` with the run lock's code. It
// starts as one from a terminal does, without this worker's variables.
function probe(): { lock: string; report: string; env: NodeJS.ProcessEnv } {
  const { TEST_WORKER_INDEX: _, TEST_PARALLEL_INDEX: __, ...env } = process.env;
  const lock = join(dir, "probe.lock");
  const report = join(dir, "probe.json");
  return { lock, report, env: { ...env, WS_E2E_PROBE_LOCK: lock, WS_E2E_PROBE_REPORT: report } };
}

const playwright = require.resolve("@playwright/test/cli");
const probeConfig = "e2e/harness/probe/probe.config.ts";

function holder(lock: string): number | null {
  try {
    return Number(readFileSync(join(lock, "pid"), "utf8").split(" ")[0]);
  } catch {
    return null;
  }
}

test("a run from the terminal holds its lock until its report is written, and frees it when it exits", async () => {
  const { lock, report, env } = probe();
  const run = spawnSync(process.execPath, [playwright, "test", "--config", probeConfig], {
    cwd: appDir,
    env,
    encoding: "utf8",
    timeout: 50_000,
  });
  expect(run.status, `${run.stdout}${run.stderr}`).toBe(0);
  // The probe's reporter wrote this in `onExit`, after the report.
  const seen: { runner: number; holder: number | null } = JSON.parse(readFileSync(report, "utf8"));
  expect(seen.holder, "the lock's owner when the report was done").toBe(seen.runner);
  expect(existsSync(lock), "the lock after the run exited").toBe(false);
});

type Message = { id?: number; method?: string; params?: unknown; result?: unknown; error?: string };

/**
 * Speaks to `playwright test-server` as an editor's test panel does: JSON
 * messages over a WebSocket, a call `{id, method, params}` answered by
 * `{id, result}` or `{id, error}`, and events `{method, params}`.
 */
async function connect(url: string) {
  const socket = new WebSocket(url);
  const waiting = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();
  const events: Message[] = [];
  socket.addEventListener("message", (event) => {
    const message: Message = JSON.parse(String(event.data));
    if (message.id === undefined) {
      events.push(message);
      return;
    }
    const call = waiting.get(message.id);
    waiting.delete(message.id);
    if (message.error !== undefined) call?.reject(new Error(message.error));
    else call?.resolve(message.result);
  });
  // A server that closes the connection or exits answers no call: say so
  // at once rather than after the test's timeout.
  const fail = () => {
    for (const call of waiting.values()) {
      call.reject(new Error("The test server closed the connection before it answered"));
    }
    waiting.clear();
  };
  socket.addEventListener("close", fail);
  socket.addEventListener("error", fail);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  let last = 0;
  return {
    events,
    call(method: string, params: object = {}): Promise<unknown> {
      if (socket.readyState !== WebSocket.OPEN) {
        return Promise.reject(new Error("The test server closed the connection"));
      }
      last += 1;
      const id = last;
      socket.send(JSON.stringify({ id, method, params }));
      return new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
    },
    close: () => socket.close(),
  };
}

test("an editor's test server lists and runs the tests while the run lock is held, and frees its lock when it ends", async () => {
  // This run holds the suite's run lock. The test server runs the probe,
  // which takes a lock of its own, as an editor would run this suite.
  const { lock, env } = probe();
  const server = spawn(
    process.execPath,
    [playwright, "test-server", "--config", probeConfig, "--host", "127.0.0.1", "--port", "0"],
    { cwd: appDir, env, stdio: ["ignore", "pipe", "inherit"] },
  );
  child = server;
  const exited = new Promise((resolve) => server.once("exit", resolve));
  const url = await new Promise<string>((resolve, reject) => {
    let out = "";
    server.stdout.on("data", (chunk: Buffer) => {
      out += chunk.toString();
      const found = /Listening on (ws:\/\/\S+)/.exec(out);
      if (found?.[1] !== undefined) resolve(found[1]);
    });
    server.once("exit", () => reject(new Error(`The test server ended: ${out}`)));
  });
  const editor = await connect(url);
  await editor.call("initialize", {
    interceptStdio: false,
    watchTestDirs: false,
    closeOnDisconnect: true,
  });
  expect(JSON.stringify(await editor.call("listTests"))).toContain(
    "runs while its runner holds the lock",
  );
  expect(await editor.call("runGlobalSetup")).toMatchObject({ status: "passed" });
  expect(holder(lock), "the lock's owner after global setup").toBe(server.pid);
  for (const run of [1, 2]) {
    editor.events.length = 0;
    expect(await editor.call("runTests"), `run ${run}`).toEqual({ status: "passed" });
    const ends = editor.events
      .filter((event) => event.method === "report")
      .map((event) => event.params);
    expect(ends, `run ${run}`).toContainEqual(
      expect.objectContaining({
        method: "onTestEnd",
        params: expect.objectContaining({
          result: expect.objectContaining({ status: "passed" }),
        }),
      }),
    );
    expect(holder(lock), `the lock's owner after run ${run}`).toBe(server.pid);
  }
  expect(await editor.call("runGlobalTeardown")).toMatchObject({ status: "passed" });
  expect(holder(lock), "the lock's owner after global teardown").toBe(server.pid);
  // UI mode runs global setup again in the same process when asked to.
  expect(await editor.call("runGlobalSetup"), "global setup again").toMatchObject({
    status: "passed",
  });
  expect(await editor.call("runGlobalTeardown")).toMatchObject({ status: "passed" });
  // With `closeOnDisconnect`, the test server ends when the editor that
  // started it disconnects.
  editor.close();
  await exited;
  expect(existsSync(lock), "the lock after the test server ended").toBe(false);
});
