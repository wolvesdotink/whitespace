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
    throw new Error("the hub tests need DATABASE_URL, see bins/ws-api/examples/test_hub.rs");
  }
  const child: ChildProcess = spawn(
    "cargo",
    ["run", "--quiet", "--locked", "-p", "ws-api", "--example", "test_hub"],
    { cwd: repo, stdio: ["pipe", "pipe", "inherit"] },
  );
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  const stop = async () => {
    // The hub stops when its stdin closes, and drops its database.
    child.stdin?.end();
    await exited;
  };

  return new Promise((resolve, reject) => {
    if (child.stdout === null) throw new Error("no stdout");
    const lines = createInterface({ input: child.stdout });
    child.once("exit", (code) => reject(new Error(`test_hub exited with ${code}`)));
    lines.once("line", (line) => {
      const value = JSON.parse(line) as { url: string; hub_root_key: string };
      resolve({ url: value.url, rootKey: fromBase64(value.hub_root_key), stop });
    });
  });
}
