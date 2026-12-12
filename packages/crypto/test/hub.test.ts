// The launcher of test/hub.ts with small Node scripts in place of the hub,
// and short injected limits, so no case waits for the real deadlines.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type HubLaunch, startHub } from "./hub.ts";

const ready = `console.log(JSON.stringify({
  url: "http://127.0.0.1:1",
  hub_root_key: "AAAA",
  database: process.env.WS_TEST_HUB_DATABASE,
}));`;
const exitOnStdinEnd = "process.stdin.resume(); process.stdin.on('end', () => process.exit(0));";
const ignoreStdin = "process.stdin.resume(); setInterval(() => {}, 1000);";

let dir: string;
// The launcher refuses to start without DATABASE_URL. These scripts ignore it.
const { DATABASE_URL: previousUrl } = process.env;
beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "ws-hub-launcher-"));
  if (previousUrl === undefined) {
    Object.assign(process.env, { DATABASE_URL: "postgres://unused/unused" });
  }
});
afterAll(() => {
  rmSync(dir, { recursive: true, force: true });
  if (previousUrl === undefined) Reflect.deleteProperty(process.env, "DATABASE_URL");
});

function node(script: string, extra: Partial<HubLaunch> = {}) {
  const dropped: string[] = [];
  const launch: Partial<HubLaunch> = {
    command: process.execPath,
    args: ["-e", script],
    dropDatabase: async (database) => {
      dropped.push(database);
    },
    startupDeadline: 10_000,
    stopGrace: 10_000,
    ...extra,
  };
  return { launch, dropped };
}

/** Whether the process `pid` still runs. A zombie that waits to be reaped does not. */
function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
  } catch {
    return false;
  }
  if (process.platform !== "linux") return true;
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    return stat.slice(stat.lastIndexOf(")") + 2)[0] !== "Z";
  } catch {
    return false;
  }
}

/** Whether `pid` stops running within `ms`, checked every 10 ms. */
async function gone(pid: number, ms: number): Promise<boolean> {
  for (let waited = 0; waited <= ms; waited += 10) {
    if (!alive(pid)) return true;
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  return false;
}

const name = /^ws_test_hub_[0-9a-f]{16}$/;

test("a command that cannot be spawned rejects and drops nothing", async () => {
  const { launch, dropped } = node("");
  await expect(startHub({ ...launch, command: join(dir, "no-such-command") })).rejects.toThrow(
    /^test_hub did not start: /,
  );
  expect(dropped).toEqual([]);
});

test("a hub that exits early rejects after its database is dropped", async () => {
  const { launch, dropped } = node("process.exit(3)");
  await expect(startHub(launch)).rejects.toThrow("test_hub exited with 3");
  expect(dropped).toHaveLength(1);
  expect(dropped[0]).toMatch(name);
});

test.each([
  ["not JSON", "console.log('not json');", "test_hub printed an unreadable line"],
  [
    "another database",
    "console.log(JSON.stringify({ url: 'u', hub_root_key: 'AAAA', database: 'other' }));",
    "test_hub printed no url, hub_root_key and database",
  ],
])("a readiness line that is %s rejects", async (_, line, message) => {
  const { launch, dropped } = node(`${line} ${exitOnStdinEnd}`);
  await expect(startHub(launch)).rejects.toThrow(message);
  expect(dropped).toHaveLength(1);
});

test("the startup deadline stops a hub that prints nothing", async () => {
  const { launch, dropped } = node(exitOnStdinEnd, { startupDeadline: 20 });
  await expect(startHub(launch)).rejects.toThrow("test_hub did not start within 20 ms");
  expect(dropped).toHaveLength(1);
});

test("a started hub stops when its stdin closes, once", async () => {
  const { launch, dropped } = node(`${ready} ${exitOnStdinEnd}`);
  const hub = await startHub(launch);
  expect(hub.url).toBe("http://127.0.0.1:1");
  expect(hub.database).toMatch(name);
  await Promise.all([hub.stop(), hub.stop()]);
  expect(dropped).toEqual([hub.database]);
});

test("a hub that ignores stdin is killed with everything it started", async () => {
  const pidFile = join(dir, "grandchild");
  // The hub starts a grandchild that ignores stdin too, as Cargo starts the hub.
  const script = `
    const { spawn } = require("node:child_process");
    const { writeFileSync } = require("node:fs");
    const grandchild = spawn(process.execPath, ["-e", ${JSON.stringify(ignoreStdin)}], {
      stdio: ["pipe", "ignore", "ignore"],
    });
    writeFileSync(${JSON.stringify(pidFile)}, String(grandchild.pid));
    ${ready}
    ${ignoreStdin}
  `;
  const { launch, dropped } = node(script, { stopGrace: 50 });
  const hub = await startHub(launch);
  const grandchild = Number(readFileSync(pidFile, "utf8"));
  expect(alive(grandchild)).toBe(true);
  await hub.stop();
  expect(dropped).toEqual([hub.database]);
  // The group got SIGKILL. The kernel ends the grandchild after kill()
  // returns, so this waits for that, at most two seconds.
  expect(await gone(grandchild, 2_000)).toBe(true);
});

test("a failed drop rejects stop with the database name", async () => {
  const { launch } = node(`${ready} ${exitOnStdinEnd}`, {
    dropDatabase: async () => {
      throw new Error("server gone");
    },
  });
  const hub = await startHub(launch);
  await expect(hub.stop()).rejects.toThrow(
    `could not drop the test database ${hub.database}: server gone`,
  );
});
