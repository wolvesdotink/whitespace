// Starts the test hub of bins/ws-api/examples/test_hub.rs and stops it.

import { type ChildProcess, spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fromBase64 } from "../src/index.ts";

export interface TestHub {
  /** `http://127.0.0.1:PORT`. */
  url: string;
  /** The encoded ML-DSA-87 hub root key. */
  rootKey: Uint8Array;
  stop(): Promise<void>;
}

const repo = join(__dirname, "..", "..", "..");

/** How long the hub may take to print its address. The first run compiles it. */
const startupDeadline = 540_000;

/** How long a hub may take to drop its database and exit once its stdin closes. */
const stopGrace = 30_000;

/**
 * Starts the hub and resolves once it printed its address. On every failure
 * to start, a deadline included, it stops the child and waits for it to
 * exit before it rejects, so no hub outlives the tests.
 */
export function startHub(): Promise<TestHub> {
  const { DATABASE_URL } = process.env;
  if (DATABASE_URL === undefined) {
    return Promise.reject(
      new Error("the hub tests need DATABASE_URL, see bins/ws-api/examples/test_hub.rs"),
    );
  }
  const child: ChildProcess = spawn(
    "cargo",
    ["run", "--quiet", "--locked", "-p", "ws-api", "--example", "test_hub"],
    { cwd: repo, stdio: ["pipe", "pipe", "inherit"] },
  );
  // `exit` does not come when the process could not be spawned, `error` does.
  let running = true;
  const exited = new Promise<void>((resolve) => {
    const done = () => {
      running = false;
      resolve();
    };
    child.once("exit", done);
    child.once("error", done);
  });

  // The hub stops when its stdin closes, and drops its database. A child
  // that does not exit within the grace period, such as Cargo still
  // compiling, is killed. Either way this waits for the exit.
  const stop = async () => {
    child.stdin?.end();
    let timer: NodeJS.Timeout | undefined;
    const grace = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, stopGrace);
    });
    await Promise.race([exited, grace]);
    clearTimeout(timer);
    if (running) child.kill("SIGKILL");
    await exited;
  };

  return new Promise<TestHub>((resolve, reject) => {
    let settled = false;
    const deadline = setTimeout(
      () => fail(new Error(`test_hub did not start within ${startupDeadline} ms`)),
      startupDeadline,
    );
    function fail(error: Error): void {
      if (settled) return;
      settled = true;
      clearTimeout(deadline);
      stop().then(
        () => reject(error),
        () => reject(error),
      );
    }
    child.once("error", (error) => fail(new Error(`test_hub did not start: ${error.message}`)));
    child.once("exit", (code) => fail(new Error(`test_hub exited with ${code}`)));
    if (child.stdout === null) {
      fail(new Error("test_hub has no stdout"));
      return;
    }
    const lines = createInterface({ input: child.stdout });
    lines.once("line", (line) => {
      try {
        const value = JSON.parse(line) as { url?: unknown; hub_root_key?: unknown };
        if (typeof value.url !== "string" || typeof value.hub_root_key !== "string") {
          throw new Error("test_hub printed no url and hub_root_key");
        }
        const hub = { url: value.url, rootKey: fromBase64(value.hub_root_key), stop };
        settled = true;
        clearTimeout(deadline);
        resolve(hub);
      } catch (error: unknown) {
        fail(error instanceof Error ? error : new Error("test_hub printed an unreadable line"));
      }
    });
  });
}
