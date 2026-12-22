// The launcher of test/hub.ts with small Node scripts in place of the hub,
// and short injected limits, so no case waits for the real deadlines.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer, type Server } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type HubLaunch, startHub, stopAllHubs } from "./hub.ts";

/** The startup deadline and stop grace of every case, in ms. */
const limit = 5_000;
// A case may wait for startup, for the stop grace and for a grandchild to
// end. The Jest limit stays above their sum.
jest.setTimeout(4 * limit);

const hubKey = 'Buffer.concat([Buffer.from([0x41]), Buffer.alloc(2592)]).toString("base64url")';
const ready = `console.log(JSON.stringify({
  url: "http://127.0.0.1:1",
  hub_root_key: ${hubKey},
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

/** Processes the stand-in hubs started outside the launcher's process group handling. */
const grandchildren: number[] = [];
/** Handshake servers to close. */
const servers: Server[] = [];

// Every case ends with no hub, grandchild or server left, also when an
// assertion fails before the case stops its hub.
afterEach(async () => {
  try {
    await stopAllHubs();
  } finally {
    for (const pid of grandchildren.splice(0)) {
      try {
        process.kill(pid, "SIGKILL");
      } catch {
        // Already gone.
      }
    }
    for (const server of servers.splice(0)) server.close();
  }
});

function node(script: string, extra: Partial<HubLaunch> = {}) {
  const dropped: { database: string; owner: string }[] = [];
  const launch: Partial<HubLaunch> = {
    command: process.execPath,
    args: ["-e", script],
    dropDatabase: async (database, owner) => {
      dropped.push({ database, owner });
    },
    startupDeadline: limit,
    stopGrace: limit,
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
    // check-allow(test-clock): polls the process until the bound of `ms`.
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  return false;
}

/**
 * A Unix socket that a stand-in hub connects to once it runs, and the
 * promise of that connection.
 */
async function handshake(): Promise<{ path: string; connected: Promise<void> }> {
  const path = join(dir, `handshake-${servers.length}.sock`);
  let connected = () => {};
  const promise = new Promise<void>((resolve) => {
    connected = resolve;
  });
  const server = createServer((socket) => {
    socket.destroy();
    connected();
  });
  servers.push(server);
  await new Promise<void>((resolve) => server.listen(path, resolve));
  return { path, connected: promise };
}

const name = /^ws_test_hub_[0-9a-f]{16}$/;
const owner = /^[0-9a-f]{16}$/;

test("the launcher refuses Windows before it starts anything", async () => {
  const platform = Object.getOwnPropertyDescriptor(process, "platform");
  Object.defineProperty(process, "platform", { value: "win32" });
  try {
    const { launch, dropped } = node(`${ready} ${exitOnStdinEnd}`);
    await expect(startHub(launch)).rejects.toThrow("the test hub launcher runs on Linux and macOS");
    expect(dropped).toEqual([]);
  } finally {
    if (platform !== undefined) Object.defineProperty(process, "platform", platform);
  }
});

// Process groups and SIGKILL: the launcher refuses Windows (see above).
const posix = process.platform === "win32" ? describe.skip : describe;

posix("on Linux and macOS", () => {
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
    expect(dropped[0]?.database).toMatch(name);
    expect(dropped[0]?.owner).toMatch(owner);
  });

  test.each([
    ["not JSON", "console.log('not json');", "test_hub printed an unreadable line"],
    [
      "another database",
      `console.log(JSON.stringify({ url: "http://127.0.0.1:1", hub_root_key: ${hubKey}, database: "other" }));`,
      "test_hub printed no url, hub_root_key and database",
    ],
    [
      "a url that is not loopback HTTP",
      `console.log(JSON.stringify({ url: "https://127.0.0.1:1", hub_root_key: ${hubKey}, database: process.env.WS_TEST_HUB_DATABASE }));`,
      "test_hub printed a url other than http://127.0.0.1:PORT",
    ],
    [
      "a url with another host",
      `console.log(JSON.stringify({ url: "http://example.com:1", hub_root_key: ${hubKey}, database: process.env.WS_TEST_HUB_DATABASE }));`,
      "test_hub printed a url other than http://127.0.0.1:PORT",
    ],
    [
      "a port out of range",
      `console.log(JSON.stringify({ url: "http://127.0.0.1:65536", hub_root_key: ${hubKey}, database: process.env.WS_TEST_HUB_DATABASE }));`,
      "test_hub printed a url other than http://127.0.0.1:PORT",
    ],
    [
      "a key of the wrong length",
      `console.log(JSON.stringify({ url: "http://127.0.0.1:1", hub_root_key: "QQAA", database: process.env.WS_TEST_HUB_DATABASE }));`,
      "test_hub printed a hub_root_key that is not an encoded ML-DSA-87 key",
    ],
    [
      "a key with another tag",
      `console.log(JSON.stringify({ url: "http://127.0.0.1:1", hub_root_key: Buffer.alloc(2593).toString("base64url"), database: process.env.WS_TEST_HUB_DATABASE }));`,
      "test_hub printed a hub_root_key that is not an encoded ML-DSA-87 key",
    ],
  ])("a readiness line with %s rejects", async (_, line, message) => {
    const { launch, dropped } = node(`${line} ${exitOnStdinEnd}`);
    await expect(startHub(launch)).rejects.toThrow(message);
    expect(dropped).toHaveLength(1);
  });

  test("the startup deadline, armed once the hub runs, stops a hub that prints nothing", async () => {
    const { path, connected } = await handshake();
    const script = `require("node:net").connect(${JSON.stringify(path)}); ${exitOnStdinEnd}`;
    const { launch, dropped } = node(script, {
      startupDeadline: 20,
      armDeadline: () => connected,
    });
    await expect(startHub(launch)).rejects.toThrow("test_hub did not start within 20 ms");
    expect(dropped).toHaveLength(1);
  });

  test("a deadline hook that throws rejects after the hub exits and its database is dropped", async () => {
    // The launcher hands the hook the hub's process id, so the case does
    // not depend on how far the hub's script got before it was stopped.
    let hub: number | undefined;
    const { launch, dropped } = node(exitOnStdinEnd, {
      armDeadline: (pid) => {
        hub = pid;
        throw new Error("the hook failed");
      },
    });
    const outcome = await startHub(launch).then(
      () => undefined,
      (error: unknown) => ({ error, dropsBefore: dropped.length }),
    );
    expect(outcome?.error).toEqual(new Error("the hook failed"));
    expect(outcome?.dropsBefore).toBe(1);
    expect(hub).toEqual(expect.any(Number));
    expect(alive(hub as number)).toBe(false);
  });

  test("a deadline hook that fails with a value no string can show still stops the hub", async () => {
    let hub: number | undefined;
    const { launch, dropped } = node(exitOnStdinEnd, {
      armDeadline: (pid) => {
        hub = pid;
        // An object without a prototype has no `toString`.
        return Promise.reject(Object.create(null));
      },
    });
    const outcome = await startHub(launch).then(
      () => undefined,
      (error: unknown) => ({ error, dropsBefore: dropped.length }),
    );
    expect(outcome?.error).toEqual(new Error("the deadline hook of the test hub failed"));
    expect(outcome?.dropsBefore).toBe(1);
    expect(hub).toEqual(expect.any(Number));
    expect(alive(hub as number)).toBe(false);
  });

  test("a started hub stops when its stdin closes, once, and gets the owner token", async () => {
    const ownerFile = join(dir, "owner");
    const script = `require("node:fs").writeFileSync(${JSON.stringify(ownerFile)}, process.env.WS_TEST_HUB_OWNER); ${ready} ${exitOnStdinEnd}`;
    const { launch, dropped } = node(script);
    const hub = await startHub(launch);
    expect(hub.url).toBe("http://127.0.0.1:1");
    expect(hub.database).toMatch(name);
    expect(hub.rootKey).toHaveLength(2593);
    await Promise.all([hub.stop(), hub.stop()]);
    expect(dropped).toEqual([{ database: hub.database, owner: readFileSync(ownerFile, "utf8") }]);
    expect(dropped[0]?.owner).toMatch(owner);
  });

  test("a hub gets no rate limit or legal texts of the shell, only the test's own", async () => {
    const envFile = join(dir, "env");
    const script = `require("node:fs").writeFileSync(${JSON.stringify(envFile)}, JSON.stringify(Object.fromEntries(Object.entries(process.env).filter(([name]) => name.startsWith("WS_API_"))))); ${ready} ${exitOnStdinEnd}`;
    const { launch } = node(script, { env: { WS_API_RATE_LIMIT_FEED: "client=1/60" } });
    Object.assign(process.env, {
      WS_API_RATE_LIMIT_HANDLE_LOOKUP: "client=1/3600",
      WS_API_RATE_LIMIT_FEED: "off",
      WS_API_LEGAL_TEXTS_DIR: "/no/such/folder",
    });
    try {
      const hub = await startHub(launch);
      await hub.stop();
    } finally {
      Reflect.deleteProperty(process.env, "WS_API_RATE_LIMIT_HANDLE_LOOKUP");
      Reflect.deleteProperty(process.env, "WS_API_RATE_LIMIT_FEED");
      Reflect.deleteProperty(process.env, "WS_API_LEGAL_TEXTS_DIR");
    }
    expect(JSON.parse(readFileSync(envFile, "utf8"))).toEqual({
      WS_API_RATE_LIMIT_FEED: "client=1/60",
    });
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
    // The launcher registers the hub before it resolves, so teardown stops it.
    const hub = await startHub(launch);
    const grandchild = Number(readFileSync(pidFile, "utf8"));
    grandchildren.push(grandchild);
    expect(alive(grandchild)).toBe(true);
    await hub.stop();
    expect(dropped).toEqual([{ database: hub.database, owner: expect.stringMatching(owner) }]);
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

  test("teardown stops a hub that is still starting", async () => {
    const { path, connected } = await handshake();
    const script = `require("node:net").connect(${JSON.stringify(path)}); ${exitOnStdinEnd}`;
    const { launch, dropped } = node(script);
    const starting = startHub(launch).then(
      () => new Error("started"),
      (error: unknown) => error,
    );
    await connected;
    await stopAllHubs();
    expect(await starting).toEqual(new Error("test_hub exited with 0"));
    expect(dropped).toHaveLength(1);
  });
});
