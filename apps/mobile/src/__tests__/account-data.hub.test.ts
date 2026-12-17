// The account export and the account deletion against the real hub, through
// the session the app uses on the web build's own environment. The hub
// seals the export and checks the deletion's signature; the client core
// opens the export. The test hub serves the API only, so this file also
// runs `ws-worker` on the hub's database: the worker delivers the deletion
// to each module's handler, which erases the account. Run with
// `pnpm test:hub`.

import { type ChildProcess, spawn } from "node:child_process";
import { createApiClient } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { loadRootKey, readAccountRecord } from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { IDBFactory } from "fake-indexeddb";
import type { ExportFile } from "../session/accountExport";
import { SessionController, type SessionState } from "../session/controller";
import { IndexedDbSecretStore } from "../session/indexedDbStore";
import { nodeFetch } from "../testing/nodeFetch";

// This project runs with the native preset, which would pick
// environment.native.ts. The web build's file is named in full.
const { defaultEnvironment } = jest.requireActual<typeof import("../session/environment")>(
  "../session/environment.ts",
);

let mockSettings: { url?: string; rootKey?: string } = {};
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => mockSettings,
}));

let hub: TestHub | undefined;
let worker: ChildProcess | undefined;

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

beforeAll(async () => {
  hub = await startHub();
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = nodeFetch;
  globals.BroadcastChannel = undefined;
  worker = startWorker(hub.database);
});

afterAll(async () => {
  Object.assign(globals, original);
  // The hub drops its database at the end, which waits for no connection
  // of the worker.
  await stopWorker();
  await stopAllHubs();
});

/** `ws-worker` on `database`, in a process group of its own. */
function startWorker(database: string): ChildProcess {
  const { DATABASE_URL: server } = process.env;
  if (server === undefined) throw new Error("DATABASE_URL is not set");
  const url = new URL(server);
  url.pathname = `/${database}`;
  return spawn("cargo", ["run", "--quiet", "--locked", "-p", "ws-worker"], {
    env: { ...process.env, DATABASE_URL: url.toString(), RUST_LOG: "warn" },
    detached: true,
    stdio: ["ignore", "ignore", "inherit"],
  });
}

async function stopWorker(): Promise<void> {
  const child = worker;
  if (child?.pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once("exit", resolve));
  process.kill(-child.pid, "SIGTERM");
  await exited;
}

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

type SignedIn = Extract<SessionState, { status: "signed_in" }>;

/** A signed-in account in a browser profile of its own, which keeps the files it saves. */
async function account(handle: string) {
  const indexedDB = new IDBFactory();
  globals.indexedDB = indexedDB;
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  const files: ExportFile[] = [];
  // The bytes the app handed over, which it wipes once the platform took them.
  const handed: Uint8Array[] = [];
  const controller = new SessionController({
    ...env,
    loadCore: async () => core,
    // The web build downloads the file; here the test keeps a copy.
    saveFile: async (file) => {
      files.push({ ...file, bytes: file.bytes.slice() });
      handed.push(file.bytes);
    },
  });
  await controller.start();
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const saved = await state.api.saveProfile({ handle, display_name: handle, bio: null });
  expect(saved).toMatchObject({ ok: true });
  return { controller, state, files, handed, store: new IndexedDbSecretStore(indexedDB) };
}

async function publish(state: SignedIn, text: string): Promise<string> {
  const signed = state.api.signText(text, "en");
  if (!signed.ok) throw new Error("signing failed");
  expect(await state.api.publish(signed.value)).toEqual({ ok: true, value: null });
  return signed.value.postId;
}

type Line = {
  type: string;
  section?: string;
  kind?: string;
  data?: { readonly post_id?: unknown; readonly handle?: unknown };
};

function linesOf(file: ExportFile): Line[] {
  const text = new TextDecoder().decode(file.bytes);
  return text
    .trimEnd()
    .split("\n")
    .map((line) => JSON.parse(line) as Line);
}

/** Waits until the hub has erased everything of `account` that its handlers erase. */
async function erased(account: string): Promise<void> {
  const client = createApiClient({ baseUrl: running().url, fetch: nodeFetch });
  // The first run compiles the worker.
  let attempt = 0;
  while (attempt < 6_000) {
    attempt += 1;
    const status = await client.get("/identity/accounts/{account}/deletion", {
      path: { account },
    });
    if (status.ok && status.data.complete) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error("the hub did not finish the erasure");
}

it("exports an account with its profile and posts into one file the app checked", async () => {
  const { controller, state, files, handed } = await account("export.one");
  const first = await publish(state, "The first post.");
  const second = await publish(state, "The second post.");

  const outcome = await state.api.exportAccount();
  expect(outcome).toMatchObject({ ok: true });
  if (!outcome.ok) throw new Error(outcome.problem.kind);
  expect(files).toHaveLength(1);
  const [file] = files;
  if (file === undefined) throw new Error("no file");
  expect(file.name).toBe(outcome.value.name);
  expect(file.name).toMatch(
    new RegExp(`^whitespace-export-${state.account}-\\d{4}-\\d{2}-\\d{2}\\.jsonl$`),
  );
  expect(file.mediaType).toBe("application/jsonl");
  // Nothing of the export stays in the app's memory.
  expect(handed[0]?.length).toBe(file.bytes.length);
  expect(handed[0]?.every((byte) => byte === 0)).toBe(true);

  const lines = linesOf(file);
  expect(lines[0]).toMatchObject({
    type: "header",
    format: "whitespace-account-export",
    version: 1,
    account: state.account,
  });
  expect(lines.at(-1)).toEqual({ type: "end", records: outcome.value.records });
  expect(lines).toContainEqual(
    expect.objectContaining({
      section: "profiles",
      kind: "profile",
      data: expect.objectContaining({ handle: "export.one" }),
    }),
  );
  const posts = lines.filter((line) => line.section === "posts" && line.kind === "post");
  expect(posts.map((line) => line.data?.post_id).sort()).toEqual([first, second].sort());
  controller.dispose();
});

it("deletes an account: its handle is held, its posts leave the feed, and the device keeps the root key", async () => {
  const leaving = await account("leaving.one");
  const post = await publish(leaving.state, "A post that goes with the account.");
  const reader = await account("reader.one");
  expect(await reader.state.api.setFollow(leaving.state.account, true)).toEqual({
    ok: true,
    value: null,
  });
  const before = await reader.state.api.readFeed(null);
  expect(before.ok && before.value.posts.map((p) => p.id)).toEqual([post]);

  await leaving.controller.deleteAccount();
  expect(leaving.controller.getState()).toMatchObject({
    status: "signed_out",
    account: leaving.state.account,
    gone: "account_deleted",
    problem: null,
  });
  // The record keeps the root key and no device key.
  expect(await readAccountRecord(leaving.store)).toMatchObject({ state: "signed_out" });
  const rootKey = await loadRootKey(await core.loadCrypto(), leaving.store);
  expect(rootKey).not.toBeNull();
  rootKey?.dispose();

  // From the moment the hub took the deletion, its posts are gone from
  // other accounts' feeds.
  const after = await reader.state.api.readFeed(null);
  expect(after).toMatchObject({ ok: true, value: { posts: [] } });
  expect(await reader.state.api.readProfileByHandle("leaving.one")).toEqual({
    ok: true,
    value: null,
  });

  // Once the hub erased the account, its handle is held for nobody (30
  // days, profiles module README, "Account deletion").
  await erased(leaving.state.account);
  expect(
    await reader.state.api.saveProfile({
      handle: "leaving.one",
      display_name: "Someone else",
      bio: null,
    }),
  ).toEqual({ ok: false, problem: { kind: "field", field: "handle", code: "handle_held" } });

  // A second deletion from the same root key gets the recorded one: the
  // device stays where it is.
  await leaving.controller.deleteAccount();
  expect(leaving.controller.getState()).toMatchObject({ status: "signed_out" });
  leaving.controller.dispose();
  reader.controller.dispose();
});
