// Builds the exported web build for one hub. The build reads the hub's
// address and root key when it bundles, and every test hub makes a new root
// key, so each hub gets its own build.

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { appDir, buildsDir } from "./paths";

export interface WebBuild {
  /** The folder `expo export` wrote. */
  readonly dir: string;
  /**
   * The path the page loads the client core chunk from, such as
   * `/_expo/static/js/web/index-<hash>.js`.
   */
  readonly coreChunk: string;
}

/** The base64 of `\0asm`, which starts the client core's inlined WebAssembly module. */
const WASM_MAGIC = "AGFzbQ";

/**
 * Builds the export for a hub on the page's own origin with `rootKey`
 * (base64url), or returns the build already made for that key. Builds run
 * one at a time across the suite's processes, since they share Metro's
 * cache.
 */
export async function buildExport(rootKey: string): Promise<WebBuild> {
  const id = createHash("sha256").update(rootKey).digest("hex").slice(0, 16);
  const dir = join(buildsDir, id);
  mkdirSync(buildsDir, { recursive: true });
  const release = await lock(join(buildsDir, ".lock"));
  try {
    if (!existsSync(join(dir, "index.html"))) {
      rmSync(dir, { recursive: true, force: true });
      await run(
        join(appDir, "node_modules", ".bin", "expo"),
        ["export", "--platform", "web", "--output-dir", dir],
        {
          ...process.env,
          EXPO_PUBLIC_HUB_URL: "/",
          EXPO_PUBLIC_HUB_ROOT_KEY: rootKey,
          EXPO_NO_TELEMETRY: "1",
          CI: "1",
        },
      );
    }
  } finally {
    release();
  }
  const scripts = join(dir, "_expo", "static", "js", "web");
  const files = readdirSync(scripts).filter((name) => name.endsWith(".js"));
  const texts = files.map((name) => ({ name, text: readFileSync(join(scripts, name), "utf8") }));
  if (!texts.some(({ text }) => text.includes(rootKey))) {
    throw new Error(
      `The export in ${dir} does not hold the hub's root key, so Metro used a stale cache. ` +
        "Delete that folder and node_modules/.cache in apps/mobile, then run the suite again.",
    );
  }
  const core = texts.filter(({ text }) => text.includes(WASM_MAGIC));
  if (core.length !== 1 || core[0] === undefined) {
    throw new Error(
      `Expected one chunk with the client core in ${scripts}, found ${core.length}. ` +
        "If the core moved, update WASM_MAGIC in e2e/harness/export.ts.",
    );
  }
  return { dir, coreChunk: `/_expo/static/js/web/${core[0].name}` };
}

function run(command: string, args: string[], env: NodeJS.ProcessEnv): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { cwd: appDir, env, stdio: ["ignore", "pipe", "pipe"] });
    let log = "";
    const keep = (chunk: Buffer) => {
      log = (log + chunk.toString()).slice(-8000);
    };
    child.stdout.on("data", keep);
    child.stderr.on("data", keep);
    child.once("error", reject);
    child.once("exit", (code, signal) => {
      if (code === 0) resolve();
      else reject(new Error(`expo export failed with ${code ?? signal}:\n${log}`));
    });
  });
}

/**
 * Takes a lock shared by the processes of this machine: a folder that holds
 * the owner's process id. A lock whose owner is gone is taken over.
 */
async function lock(path: string): Promise<() => void> {
  for (let wait = 50; ; wait = Math.min(wait * 2, 1000)) {
    try {
      mkdirSync(path);
      writeFileSync(join(path, "pid"), String(process.pid));
      return () => rmSync(path, { recursive: true, force: true });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    }
    if (!alive(path)) {
      rmSync(path, { recursive: true, force: true });
      continue;
    }
    await new Promise((resolve) => setTimeout(resolve, wait));
  }
}

function alive(path: string): boolean {
  let pid: number;
  try {
    pid = Number(readFileSync(join(path, "pid"), "utf8"));
  } catch {
    // The owner made the folder and has not written its id yet.
    return true;
  }
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}
