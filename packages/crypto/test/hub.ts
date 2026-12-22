// Starts the test hub of bins/ws-api/examples/test_hub.rs and stops it.

import { type ChildProcess, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fromBase64 } from "../src/index.ts";

export interface TestHub {
  /** `http://127.0.0.1:PORT`, checked before startup resolves. */
  url: string;
  /** The encoded ML-DSA-87 hub root key, checked for its tag and length. */
  rootKey: Uint8Array;
  /** The database the launcher named for this hub. */
  database: string;
  /**
   * The first owner's staff id, 32 hex digits, when the hub was started with
   * `WS_STAFF_FIRST_OWNER_KEY` in `env`; null otherwise.
   */
  firstOwner: string | null;
  stop(): Promise<void>;
}

/** What `startHub` runs and how long it waits. The defaults run the real hub. */
export interface HubLaunch {
  /**
   * The hub's command. It gets the database name in `WS_TEST_HUB_DATABASE`
   * and the owner token in `WS_TEST_HUB_OWNER`.
   */
  readonly command: string;
  readonly args: readonly string[];
  /**
   * Drops the database with its owner token, and the hub's storage
   * directory with it, after the hub has exited and its process group got
   * SIGKILL.
   */
  readonly dropDatabase: (database: string, owner: string) => Promise<void>;
  /** How long the hub may take to print its address, once the deadline is armed. */
  readonly startupDeadline: number;
  /**
   * Resolves when the startup deadline starts counting. By default it
   * counts from the call. A test passes a handshake from its stand-in hub,
   * so a short deadline cannot expire before that hub runs. The hook gets
   * the hub's process id, or `undefined` if the hub could not be spawned.
   */
  readonly armDeadline: (pid: number | undefined) => Promise<void>;
  /** How long the hub may take to exit once its stdin closes. */
  readonly stopGrace: number;
  /**
   * More environment for the hub, such as `WS_API_RATE_LIMIT_<CLASS>`
   * settings. The test hub turns every rate limit off but those it is given
   * here: the launcher drops every `WS_API_RATE_LIMIT_` variable of its own
   * environment before it adds these.
   */
  readonly env: Readonly<Record<string, string>>;
}

const repo = join(__dirname, "..", "..", "..");
const cargoArgs = ["run", "--quiet", "--locked", "-p", "ws-api", "--example", "test_hub"];

/**
 * `startHub(withHandlers)` starts the hub with `--handlers`: it also
 * delivers outbox events to every module's handlers, as `ws-worker` does in
 * a deployment, and stops them with itself when its stdin closes.
 */
export const withHandlers: Partial<HubLaunch> = {
  args: [...cargoArgs, "--", "--handlers"],
};

/** The first run compiles the hub, so the deadlines are long. */
const defaults: HubLaunch = {
  command: "cargo",
  args: cargoArgs,
  dropDatabase: (database, owner) =>
    runToEnd("cargo", [...cargoArgs, "--", "--drop", database, owner], 540_000),
  startupDeadline: 540_000,
  armDeadline: () => Promise.resolve(),
  stopGrace: 30_000,
  env: {},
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

/**
 * `value` as an error. A value that is no `Error` and cannot be converted
 * to a string, such as an object without a prototype, gets `fallback` as
 * its message.
 */
function asError(value: unknown, fallback: string): Error {
  if (value instanceof Error) return value;
  try {
    return new Error(String(value));
  } catch {
    return new Error(fallback);
  }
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
    // check-allow(test-clock): a deadline that ends the wait, not a wait for a state.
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

/** The address the hub prints: HTTP on 127.0.0.1 and a port. */
function isLoopbackUrl(url: string): boolean {
  const match = /^http:\/\/127\.0\.0\.1:([1-9][0-9]{0,4})$/.exec(url);
  return match !== null && Number(match[1]) <= 65_535;
}

/** An encoded ML-DSA-87 verifying key: the tag 0x41 and 2592 bytes. */
const hubKeyTag = 0x41;
const hubKeyLength = 1 + 2592;

/** The stop functions of the hubs that have not stopped yet. */
const running = new Set<() => Promise<void>>();

/**
 * Stops every hub `startHub` started that has not stopped, including those
 * still starting, for test teardown. It rejects with the first failure
 * once every stop has settled.
 */
export async function stopAllHubs(): Promise<void> {
  const results = await Promise.allSettled([...running].map((stop) => stop()));
  const failed = results.find((result) => result.status === "rejected");
  if (failed !== undefined) throw failed.reason;
}

const NOT_INHERITED = ["WS_API_LEGAL_TEXTS_DIR", "WS_STAFF_FIRST_OWNER_KEY"];

/**
 * The environment of this process without its rate limit settings, its legal
 * texts and its first owner. The hub reads `WS_API_RATE_LIMIT_<CLASS>`,
 * `WS_API_LEGAL_TEXTS_DIR` and `WS_STAFF_FIRST_OWNER_KEY`, and one set in
 * the developer's shell or in CI must not change what a test sees. A test
 * passes its own in `env`.
 */
function inheritedEnv(): NodeJS.ProcessEnv {
  // A copy with the names taken out keeps the type of `process.env`, which
  // the app's type check widens with required names.
  const env = { ...process.env };
  for (const name of Object.keys(env)) {
    if (name.startsWith("WS_API_RATE_LIMIT_") || NOT_INHERITED.includes(name)) {
      delete env[name];
    }
  }
  return env;
}

/**
 * Starts the hub and resolves once it printed a loopback HTTP address, an
 * encoded ML-DSA-87 key and the database name the launcher chose. The hub
 * runs as the leader of its own process group (Linux and macOS).
 *
 * `stop`, and every failure to start, a deadline included, closes the
 * hub's stdin, sends SIGKILL to the hub's process group if the hub has not
 * exited within the grace period, and waits for the hub to exit. It then
 * sends SIGKILL to the group again, for any process that outlived the hub.
 *
 * After stopping the process group, the launcher attempts to drop the
 * configured database and reports the database name if that command
 * fails. The real hub's drop command waits for a creation in progress and
 * removes the database only if it carries the owner token the launcher
 * passed to the hub (see bins/ws-api/examples/test_hub.rs). Nothing is
 * dropped if the command could not be spawned. Startup rejects, or `stop`
 * settles, only after that.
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
  const owner = randomBytes(8).toString("hex");
  const started = start(launch.command, launch.args, {
    ...inheritedEnv(),
    ...launch.env,
    WS_TEST_HUB_DATABASE: database,
    WS_TEST_HUB_OWNER: owner,
  });

  let stopping: Promise<void> | undefined;
  const stop = (): Promise<void> => {
    stopping ??= (async () => {
      try {
        await stopGroup(started, launch.stopGrace);
        if (!(await started.spawned)) return;
        try {
          await launch.dropDatabase(database, owner);
        } catch (error: unknown) {
          const reason = asError(error, "the drop failed").message;
          throw new Error(`could not drop the test database ${database}: ${reason}`);
        }
      } finally {
        running.delete(stop);
      }
    })();
    return stopping;
  };
  running.add(stop);

  return new Promise<TestHub>((resolve, reject) => {
    let settled = false;
    let deadline: NodeJS.Timeout | undefined;
    // Run the hook after registering the startup handlers. Routes
    // synchronous throws and promise rejections through the same handler.
    Promise.resolve()
      .then(() => launch.armDeadline(started.child.pid))
      .then(
        () => {
          if (settled) return;
          deadline = setTimeout(
            () => fail(new Error(`test_hub did not start within ${launch.startupDeadline} ms`)),
            launch.startupDeadline,
          );
        },
        (error: unknown) => fail(asError(error, "the deadline hook of the test hub failed")),
      );
    function fail(error: Error): void {
      if (settled) return;
      settled = true;
      clearTimeout(deadline);
      stop().then(
        () => reject(error),
        (stopError: unknown) =>
          reject(
            new Error(`${error.message}; then ${asError(stopError, "the stop failed").message}`),
          ),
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
      let value: {
        url?: unknown;
        hub_root_key?: unknown;
        database?: unknown;
        first_owner?: unknown;
      };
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
      if (!isLoopbackUrl(value.url)) {
        fail(new Error("test_hub printed a url other than http://127.0.0.1:PORT"));
        return;
      }
      let rootKey: Uint8Array;
      try {
        rootKey = fromBase64(value.hub_root_key);
      } catch {
        fail(new Error("test_hub printed an unreadable hub_root_key"));
        return;
      }
      if (rootKey.length !== hubKeyLength || rootKey[0] !== hubKeyTag) {
        fail(new Error("test_hub printed a hub_root_key that is not an encoded ML-DSA-87 key"));
        return;
      }
      settled = true;
      clearTimeout(deadline);
      const firstOwner = typeof value.first_owner === "string" ? value.first_owner : null;
      resolve({ url: value.url, rootKey, database, firstOwner, stop });
    });
  });
}
