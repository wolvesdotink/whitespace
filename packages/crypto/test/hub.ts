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
  const exited = new Promise<void>((resolve) => {
    child.once("exit", () => resolve());
    child.once("error", () => resolve());
  });
  const stop = async () => {
    // The hub stops when its stdin closes, and drops its database.
    child.stdin?.end();
    await exited;
  };

  return new Promise<TestHub>((resolve, reject) => {
    let settled = false;
    const fail = (error: Error) => {
      if (settled) return;
      settled = true;
      // Ask a hub that did start to stop and drop its database.
      child.stdin?.end();
      reject(error);
    };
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
        resolve(hub);
      } catch (error: unknown) {
        fail(error instanceof Error ? error : new Error("test_hub printed an unreadable line"));
      }
    });
  });
}
