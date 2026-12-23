// The account export and the account deletion against the real hub, through
// the session the app uses on the web build's own environment. The hub
// seals the export and checks the deletion's signature; the client core
// opens the export. The test hub runs with `--handlers`, so it also
// delivers the deletion to each module's handler, which erases the
// account, as `ws-worker` does in a deployment. Run with `pnpm test:hub`.

import { createApiClient } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { loadRootKey, readAccountRecord } from "@whitespace/crypto";
import { startHub, stopAllHubs, type TestHub, withHandlers } from "@whitespace/crypto/test-hub";
import { IDBFactory } from "fake-indexeddb";
import type { ExportFile } from "../session/accountExport";
import { SessionController, type SessionState } from "../session/controller";
import type { SessionEnvironment } from "../session/environment-types";
import { IndexedDbSecretStore } from "../session/indexedDbStore";
import { nodeFetch } from "../testing/nodeFetch";
import { publishText } from "../testing/publish";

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

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

beforeAll(async () => {
  hub = await startHub(withHandlers);
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = nodeFetch;
  globals.BroadcastChannel = undefined;
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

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
  // Whether the answer to a request the hub took is lost on its way back.
  const line = { loses: (_url: string) => false };
  const environment: SessionEnvironment = {
    ...env,
    fetch: async (input, init) => {
      const answer = await env.fetch(input, init);
      if (line.loses(input)) throw new TypeError("the connection dropped");
      return answer;
    },
    loadCore: async () => core,
    // The web build downloads the file; here the test keeps a copy.
    saveFile: async (file) => {
      files.push({ ...file, bytes: file.bytes.slice() });
      handed.push(file.bytes);
    },
  };
  const controller = new SessionController(environment);
  await controller.start();
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const saved = await state.api.saveProfile({ handle, display_name: handle, bio: null });
  expect(saved).toMatchObject({ ok: true });
  const store = new IndexedDbSecretStore(indexedDB);
  return { controller, state, files, handed, store, environment, line };
}

async function publish(state: SignedIn, text: string): Promise<string> {
  return publishText(state.api, text);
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
  // The hub's dispatcher looks every second, and a handler that fails is
  // tried again after one second, then two: a minute is ample.
  let attempt = 0;
  while (attempt < 1_200) {
    attempt += 1;
    const status = await client.get("/identity/accounts/{account}/deletion", {
      path: { account },
    });
    if (status.ok && status.data.complete) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error("the hub did not finish the erasure");
}

it("exports an account with its profile, posts and follows into one file the app checked", async () => {
  const { controller, state, files, handed } = await account("export.one");
  const first = await publish(state, "The first post.");
  const second = await publish(state, "The second post.");
  const other = await account("export.other");
  expect(await state.api.setFollow(other.state.account, true)).toEqual({ ok: true, value: null });
  expect(await other.state.api.setFollow(state.account, true)).toEqual({ ok: true, value: null });
  other.controller.dispose();

  const outcome = await state.api.exportAccount();
  expect(outcome).toMatchObject({ ok: true });
  if (!outcome.ok) throw new Error(outcome.problem.kind);
  expect(files).toHaveLength(1);
  const [file] = files;
  if (file === undefined) throw new Error("no file");
  expect(file.name).toBe(outcome.value?.name);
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
  expect(lines.at(-1)).toEqual({ type: "end", records: outcome.value?.records });
  expect(lines).toContainEqual(
    expect.objectContaining({
      section: "profiles",
      kind: "profile",
      data: expect.objectContaining({ handle: "export.one" }),
    }),
  );
  const posts = lines.filter((line) => line.section === "posts" && line.kind === "post");
  expect(posts.map((line) => line.data?.post_id).sort()).toEqual([first, second].sort());
  // The other account appears only as the other end of the two follows.
  const naming = lines.filter((line) => JSON.stringify(line).includes(other.state.account));
  expect(naming.map((line) => [line.section, line.kind]).sort()).toEqual([
    ["social", "follower"],
    ["social", "following"],
  ]);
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
    gone: "deletion_accepted",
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

it("reads the signed-in account's usage as an empty page from the real hub", async () => {
  const { controller, state } = await account("usage.reader");
  const answer = await state.api.readUsage(null);
  expect(answer).toMatchObject({ ok: true });
  if (!answer.ok) throw new Error("unexpected");
  expect(Array.isArray(answer.value.days)).toBe(true);
  expect(answer.value.days).toHaveLength(0);
  controller.dispose();
});

it("settles a replacement whose answer was lost at the next start, and shows the old words no more", async () => {
  const { controller, state, environment, line } = await account("rotated");
  const { replacement } = state.api;
  // The person never wrote the words down, so the device types them.
  const ready = await replacement.prepare();
  expect(ready).toMatchObject({ devices: [{ own: true, newUntil: null }], held: true });
  let sent = false;
  line.loses = (url) => {
    sent ||= url.endsWith("/root-key-changes");
    return sent;
  };
  const fresh = replacement.fresh();
  expect(await replacement.replace({ old: null, fresh, keep: [] })).toMatchObject({
    kind: "waiting",
  });
  controller.dispose();

  line.loses = () => false;
  const next = new SessionController(environment);
  await next.start();
  const started = next.getState();
  if (started.status !== "signed_in") throw new Error(started.status);
  // Not at the step that shows the old words as the ones to keep.
  expect(started).toMatchObject({ step: "profile", phraseDue: false });
  const { api } = started;
  expect(await api.replacement.resume()).toEqual({ kind: "replaced", at: expect.any(Number) });
  expect(await api.replacement.resume()).toBeNull();
  expect(await api.replacement.check(fresh)).toBeNull();
  // The posts verify with the new root key.
  await publish(started, "A post after the new words.");
  expect(await api.readPosts(null)).toMatchObject({
    ok: true,
    value: { posts: [{ kind: "text" }] },
  });
  next.dispose();
});
