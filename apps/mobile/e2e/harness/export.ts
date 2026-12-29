// Builds the exported web build for a hub. The build reads the hub's address
// and root key when it bundles. The hubs of the suite have one root key and
// few addresses (`stack.ts`), so most stacks find their build made.

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { lock } from "./lock";
import { appDir, buildsDir } from "./paths";

export interface WebBuild {
  /** The folder `expo export` wrote. */
  readonly dir: string;
  /**
   * The path the page loads the client core chunk from, such as
   * `/_expo/static/js/web/index-<hash>.js`.
   */
  readonly coreChunk: string;
  /** The same for the messenger, which the page loads with the first look at messages. */
  readonly messengerChunk: string;
}

/** The base64 of `\0asm`, which starts each inlined WebAssembly module. */
const WASM_MAGIC = "AGFzbQ";

/** A function of the client core's module, which only its glue names. */
const CORE_FUNCTION = "rootkey_generate";

export interface BuildOptions {
  /** The hub's root key, base64url. */
  readonly rootKey: string;
  /** `EXPO_PUBLIC_HUB_URL`: `/` for the page's own origin, or the hub's address. */
  readonly hubUrl: string;
  /** Whether the way to connect a computer of one's own shows (`src/node/open.ts`). */
  readonly ownComputer: boolean;
  /** Where to write it, in place of a folder named after the others. */
  readonly dir?: string;
  /** Whether the build offers videos and sound, in a story too (`EXPO_PUBLIC_RECORDINGS`, `EXPO_PUBLIC_VIDEO_STORIES`). */
  readonly recordings?: boolean;
  /** Whether the app offers messages (`EXPO_PUBLIC_MESSAGES`). */
  readonly messages?: boolean;
  /** Whether projects can be made public and organisations followed and post (`src/members/offered.ts`). */
  readonly pages?: boolean;
  /** Whether the app offers requests to work together (`EXPO_PUBLIC_COLLABORATIONS`). */
  readonly collaborations?: boolean;
  /** Whether the app offers the way back by mail (`EXPO_PUBLIC_WAY_BACK`). */
  readonly wayBack?: boolean;
}

/**
 * Builds the export for a hub, or returns the build already made for the
 * same key and address. Builds run one at a time across the suite's
 * processes, since they share Metro's cache.
 */
export async function buildExport({
  rootKey,
  hubUrl,
  ownComputer,
  recordings = false,
  messages = false,
  pages = false,
  collaborations = false,
  wayBack = false,
  dir: chosen,
}: BuildOptions): Promise<WebBuild> {
  const offers = {
    EXPO_PUBLIC_OWN_COMPUTER: ownComputer ? "open" : "",
    EXPO_PUBLIC_RECORDINGS: recordings ? "on" : "",
    EXPO_PUBLIC_VIDEO_STORIES: recordings ? "on" : "",
    EXPO_PUBLIC_MESSAGES: messages ? "on" : "",
    EXPO_PUBLIC_PROJECTS: pages ? "on" : "",
    EXPO_PUBLIC_VOICES: pages ? "on" : "",
    EXPO_PUBLIC_COLLABORATIONS: collaborations ? "on" : "",
    EXPO_PUBLIC_WAY_BACK: wayBack ? "on" : "",
  };
  const id = createHash("sha256")
    .update(`${rootKey} ${hubUrl} ${Object.values(offers)}`)
    .digest("hex")
    .slice(0, 16);
  const dir = chosen ?? join(buildsDir, id);
  mkdirSync(buildsDir, { recursive: true });
  const release = await lock(join(buildsDir, ".lock"));
  try {
    if (!existsSync(join(dir, "index.html"))) {
      rmSync(dir, { recursive: true, force: true });
      await exportWeb(dir, {
        EXPO_PUBLIC_HUB_URL: hubUrl,
        EXPO_PUBLIC_HUB_ROOT_KEY: rootKey,
        ...offers,
        EXPO_PUBLIC_VERSION: "of this test",
      });
    }
  } finally {
    release();
  }
  const texts = scriptsOf(dir);
  if (holdsFixtures(dir)) {
    throw new Error(
      `The export in ${dir} holds the made-up accounts of the tests. ` +
        "A screen of the app imports from src/testing, e2e or the fixtures of packages/ui.",
    );
  }
  if (!texts.some(({ text }) => text.includes(rootKey))) {
    throw new Error(
      `The export in ${dir} does not hold the hub's root key, so Metro used a stale cache. ` +
        "Delete that folder and node_modules/.cache in apps/mobile, then run the suite again.",
    );
  }
  // The messenger is a chunk of its own, so that no visit loads it for nothing.
  const modules = texts.filter(({ text }) => text.includes(WASM_MAGIC));
  const core = modules.filter(({ text }) => text.includes(CORE_FUNCTION));
  const messenger = modules.filter((module) => !core.includes(module));
  if (core.length !== 1 || messenger.length !== 1 || !core[0] || !messenger[0]) {
    throw new Error(
      `Expected one chunk with the client core and one with the messenger in ${dir}, ` +
        `found ${core.length} and ${messenger.length}. ` +
        "If the core moved, update CORE_FUNCTION in e2e/harness/export.ts.",
    );
  }
  const path = ({ name }: { name: string }) => `/_expo/static/js/web/${name}`;
  return { dir, coreChunk: path(core[0]), messengerChunk: path(messenger[0]) };
}

const SCRIPTS = join("_expo", "static", "js", "web");

function scriptsOf(dir: string): { readonly name: string; readonly text: string }[] {
  const names = readdirSync(join(dir, SCRIPTS)).filter((name) => name.endsWith(".js"));
  return names.map((name) => ({ name, text: readFileSync(join(dir, SCRIPTS, name), "utf8") }));
}

/**
 * Whether the build in `dir` holds the content of the tests, by the name that
 * the fixtures of the app and those of `packages/ui` share. The build of the
 * picture comparison does; one that ships must not.
 */
export function holdsFixtures(dir: string): boolean {
  return scriptsOf(dir).some(({ text }) => text.includes("Quellenberg-Wintersonne"));
}

/** Runs `expo export` for the web into `dir`, with `settings` in its environment. */
export function exportWeb(dir: string, settings: Record<string, string>): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(
      join(appDir, "node_modules", ".bin", "expo"),
      ["export", "--platform", "web", "--output-dir", dir],
      {
        cwd: appDir,
        env: {
          ...process.env,
          EXPO_PUBLIC_WEB_APP_URL: "http://localhost",
          ...settings,
          EXPO_NO_TELEMETRY: "1",
          CI: "1",
        },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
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
