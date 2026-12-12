// Starts the test hub of bins/ws-api/examples/test_hub.rs and stops it.

import { type ChildProcess, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fromBase64 } from "../src/index.ts";

export interface TestHub {
  /** `http://127.0.0.1:PORT`. */
  url: string;
  /** The encoded ML-DSA-87 hub root key. */
  rootKey: Uint8Array;
  /** The database the launcher named for this hub. */
  database: string;
  stop(): Promise<void>;
}

/** What `startHub` runs and how long it waits. The defaults run the real hub. */
export interface HubLaunch {
  /** The hub's command. It gets the database name in `WS_TEST_HUB_DATABASE`. */
  readonly command: string;
  readonly args: readonly string[];
  /** Drops the database, after the hub has exited and its process group got SIGKILL. */
  readonly dropDatabase: (database: string) => Promise<void>;
  /** How long the hub may take to print its address. */
  readonly startupDeadline: number;
  /** How long the hub may take to exit once its stdin closes. */
  readonly stopGrace: number;
}

const repo = join(__dirname, "..", "..", "..");
const cargoArgs = ["run", "--quiet", "--locked", "-p", "ws-api", "--example", "test_hub"];

/** The first run compiles the hub, so the deadlines are long. */
const defaults: HubLaunch = {
  command: "cargo",
  args: cargoArgs,
  dropDatabase: (database) => runToEnd("cargo", [...cargoArgs, "--", "--drop", database], 540_000),
  startupDeadline: 540_000,
  stopGrace: 30_000,
};

/** A process started in its own process group, and its exit. */
interface Started {
  readonly child: ChildProcess;
  /** Resolves when the process exits, or at once if it could not be spawned. */
  readonly exited: Promise<void>;
  /** Resolves `true` once the process is spawned, `false` if spawning failed. */
  readonly spawned: Promise<boolean>;
}

function start(command: string, args: readonly string[], env: NodeJS.ProcessEnv): Started {
  // `detached` makes the child the leader of a new process group, so a
  // signal to the group also reaches what it started, such as the hub
  // under Cargo.
  const child = spawn(command, [...args], {
    cwd: repo,
    env,
    stdio: ["pipe", "pipe", "inherit"],
    detached: true,
  });
  // Writing to a process that has exited fails on the stream. Stopping
  // closes stdin in any case, so that failure is expected.
  child.stdin?.on("error", () => {});
  let ran = false;
  const spawned = new Promise<boolean>((resolve) => {
    child.once("spawn", () => {
      ran = true;
      resolve(true);
    });
    child.once("error", () => resolve(ran));
  });
  const exited = new Promise<void>((resolve) => {
    child.once("exit", () => resolve());
    // An `error` before `spawn` means there is no process to wait for. An
    // `error` after it, such as a failed signal, says nothing about exit.
    child.once("error", () => {
      if (!ran) resolve();
    });
  });
  return { child, exited, spawned };
}

/** Sends SIGKILL to the process group led by `pid`. A group that is gone is fine. */
function killGroup(pid: number | undefined): void {
  if (pid === undefined) return;
  try {
    process.kill(-pid, "SIGKILL");
  } catch (error: unknown) {
    if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error;
  }
}

/** Resolves `true` if `promise` settles within `ms`, `false` otherwise. */
async function within(promise: Promise<unknown>, ms: number): Promise<boolean> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<boolean>((resolve) => {
    timer = setTimeout(() => resolve(false), ms);
  });
  try {
    return await Promise.race([promise.then(() => true), late]);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Closes stdin, gives the process `grace` ms to exit, then kills its
 * process group, and waits for the exit. Afterwards it kills the group
 * again, for any member that outlived the leader.
 */
async function stopGroup(started: Started, grace: number): Promise<void> {
  started.child.stdin?.end();
  if (!(await within(started.exited, grace))) killGroup(started.child.pid);
  await started.exited;
  if (await started.spawned) killGroup(started.child.pid);
}

/** Runs a command to its end in its own process group, killing the group after `deadline` ms. */
async function runToEnd(command: string, args: readonly string[], deadline: number) {
  const started = start(command, args, process.env);
  started.child.stdout?.resume();
  let code: number | null = null;
  started.child.once("exit", (exit) => {
    code = exit;
  });
  if (!(await started.spawned)) throw new Error(`${command} could not be started`);
  const finished = await within(started.exited, deadline);
  await stopGroup(started, 0);
  if (!finished) throw new Error(`${command} did not finish within ${deadline} ms`);
  if (code !== 0) throw new Error(`${command} exited with ${code}`);
}

/** A new database name of the form test_hub.rs accepts. */
function newDatabaseName(): string {
  return `ws_test_hub_${randomBytes(8).toString("hex")}`;
}

/**
 * Starts the hub and resolves once it printed its address and the database
 * name the launcher chose. The hub runs as the leader of its own process
 * group (Linux and macOS).
 *
 * `stop`, and every failure to start, a deadline included, closes the
 * hub's stdin, sends SIGKILL to the hub's process group if the hub has not
 * exited within the grace period, and waits for the hub to exit. It then
 * sends SIGKILL to the group again, for any process that outlived the hub.
 * Unless the command could not be spawned, the launcher then drops the
 * database itself, so a killed hub leaves no database behind. Startup
 * rejects, or `stop` resolves, only after that. If dropping fails, the
 * error names the database.
 */
export function startHub(overrides: Partial<HubLaunch> = {}): Promise<TestHub> {
  const launch = { ...defaults, ...overrides };
  const { DATABASE_URL } = process.env;
  if (DATABASE_URL === undefined) {
    return Promise.reject(
      new Error("the hub tests need DATABASE_URL, see bins/ws-api/examples/test_hub.rs"),
    );
  }
  if (process.platform === "win32") {
    return Promise.reject(new Error("the test hub launcher runs on Linux and macOS"));
  }
  const database = newDatabaseName();
  const started = start(launch.command, launch.args, {
    ...process.env,
    WS_TEST_HUB_DATABASE: database,
  });

  let stopping: Promise<void> | undefined;
  const stop = (): Promise<void> => {
    stopping ??= (async () => {
      await stopGroup(started, launch.stopGrace);
      if (!(await started.spawned)) return;
      try {
        await launch.dropDatabase(database);
      } catch (error: unknown) {
        const reason = error instanceof Error ? error.message : String(error);
        throw new Error(`could not drop the test database ${database}: ${reason}`);
      }
    })();
    return stopping;
  };

  return new Promise<TestHub>((resolve, reject) => {
    let settled = false;
    const deadline = setTimeout(
      () => fail(new Error(`test_hub did not start within ${launch.startupDeadline} ms`)),
      launch.startupDeadline,
    );
    function fail(error: Error): void {
      if (settled) return;
      settled = true;
      clearTimeout(deadline);
      stop().then(
        () => reject(error),
        (stopError: unknown) =>
          reject(new Error(`${error.message}; then ${(stopError as Error).message}`)),
      );
    }
    started.child.once("error", (error) => {
      started.spawned.then((ran) => {
        if (!ran) fail(new Error(`test_hub did not start: ${error.message}`));
      });
    });
    started.child.once("exit", (code, signal) =>
      fail(new Error(`test_hub exited with ${code ?? signal}`)),
    );
    if (started.child.stdout === null) {
      fail(new Error("test_hub has no stdout"));
      return;
    }
    const lines = createInterface({ input: started.child.stdout });
    lines.once("line", (line) => {
      let value: { url?: unknown; hub_root_key?: unknown; database?: unknown };
      try {
        value = JSON.parse(line) as typeof value;
      } catch {
        fail(new Error("test_hub printed an unreadable line"));
        return;
      }
      if (
        typeof value !== "object" ||
        value === null ||
        typeof value.url !== "string" ||
        typeof value.hub_root_key !== "string" ||
        value.database !== database
      ) {
        fail(new Error("test_hub printed no url, hub_root_key and database"));
        return;
      }
      let rootKey: Uint8Array;
      try {
        rootKey = fromBase64(value.hub_root_key);
      } catch {
        fail(new Error("test_hub printed an unreadable hub_root_key"));
        return;
      }
      settled = true;
      clearTimeout(deadline);
      resolve({ url: value.url, rootKey, database, stop });
    });
  });
}
