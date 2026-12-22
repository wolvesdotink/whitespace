// The export and the deletion of an account against the real hub: the
// export's key pair, its signed request and the opening of the sealed
// answer, and a deletion signed by the root key.

import { randomBytes } from "node:crypto";
import { createApiClient, type Signer } from "@whitespace/api-client";
import { wasmBase64 } from "../src/generated/wasm.ts";
import * as glue from "../src/generated/ws_ffi.js";
import {
  type CreateAccountResult,
  createAccount,
  type ExportRequest,
  fromBase64,
  loadCrypto,
  loadRootKey,
  MemorySecretStore,
  type RootKey,
  type Session,
  systemClock,
  toHex,
  type UnixSeconds,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let hub: TestHub | undefined;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub();
});

afterAll(async () => {
  await stopAllHubs();
});

function running(): TestHub {
  if (hub === undefined) throw new Error("the hub did not start");
  return hub;
}

async function newAccount(): Promise<
  Extract<CreateAccountResult, { ok: true }> & { rootKey: RootKey }
> {
  const store = new MemorySecretStore();
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const rootKey = await loadRootKey(crypto, store);
  if (rootKey === null) throw new Error("no root key");
  return { ...created, rootKey };
}

/** The hub's sealed answer to an export that `session` signs for `request`. */
async function exportFor(
  session: Session,
  request: ExportRequest,
): Promise<{ sealed: Uint8Array; signature: string; started: UnixSeconds }> {
  // The signer is the session's, and the request id is the hash of the
  // signature it made, so the header it returns is kept for the opening.
  let signature: string | undefined;
  const signer: Signer = (input) => {
    signature = session.signRequest(input, systemClock());
    return signature;
  };
  const exporting = createApiClient({
    baseUrl: running().url,
    signer,
    allowCleartextSigning: true,
  });
  const started = systemClock();
  const answer = await exporting.post("/identity/accounts/{account}/export", {
    path: { account: session.accountText },
    body: request.body(),
  });
  if (!answer.ok) throw new Error(answer.error.message);
  const sealed = answer.data.bytes;
  if (sealed === undefined || signature === undefined) throw new Error("no bytes");
  return { sealed, signature, started };
}

/** How often `needle` occurs in the client core's WebAssembly memory. */
async function inCoreMemory(needle: Uint8Array): Promise<number> {
  // The module is loaded already, so this hands back its exports and does
  // not compile the module again.
  const loaded = await glue.default({ module_or_path: fromBase64(wasmBase64) });
  const memory = new Uint8Array(loaded.memory.buffer);
  let count = 0;
  for (
    let at = memory.indexOf(needle[0] ?? 0);
    at !== -1;
    at = memory.indexOf(needle[0] ?? 0, at + 1)
  ) {
    if (needle.every((byte, i) => memory[at + i] === byte)) count += 1;
  }
  return count;
}

/** The lines of a bundle, each parsed. */
function linesOf(bundle: Uint8Array): Record<string, unknown>[] {
  const text = new TextDecoder("utf-8", { fatal: true }).decode(bundle);
  expect(text.endsWith("\n")).toBe(true);
  return text
    .slice(0, -1)
    .split("\n")
    .map((line) => JSON.parse(line) as Record<string, unknown>);
}

test("an export opens with its own key pair into the bundle of the account", async () => {
  const created = await newAccount();
  const { client, session } = created;
  const saved = await client.put("/profiles/me", {
    body: { handle: "export.e2e", display_name: "Export e2e" },
  });
  if (!saved.ok) throw new Error(saved.error.message);

  const request = crypto.createExportRequest(session.account, running().rootKey);
  const { sealed, signature, started } = await exportFor(session, request);

  const lines = linesOf(request.open(signature, sealed, started));
  expect(lines[0]).toMatchObject({
    type: "header",
    format: "whitespace-account-export",
    version: 1,
    account: session.accountText,
    hub: toHex(crypto.hubAudience(running().rootKey)),
  });
  const records = lines.slice(1, -1);
  expect(lines.at(-1)).toEqual({ type: "end", records: records.length });
  expect(records).toContainEqual(
    expect.objectContaining({
      section: "profiles",
      data: expect.objectContaining({ handle: "export.e2e" }),
    }),
  );

  // Section 10.9: one result per request. The key pair is gone.
  expect(() => request.open(signature, sealed, started)).toThrow("invalid_input");
});

/**
 * A new account whose profile bio is a marker no other test uses, and how
 * often the marker is in the client core's memory now: signing the
 * profile's request copied its body there.
 */
async function markedAccount(handle: string) {
  const { client, session } = await newAccount();
  const marker = `marker${randomBytes(12).toString("hex")}`;
  const saved = await client.put("/profiles/me", {
    body: { handle, display_name: handle, bio: marker },
  });
  if (!saved.ok) throw new Error(saved.error.message);
  const needle = new TextEncoder().encode(marker);
  return { session, marker, needle, before: await inCoreMemory(needle) };
}

test("an opened and wiped export leaves no copy of its records in the client core's memory", async () => {
  const { session, marker, needle, before } = await markedAccount("memory.e2e");
  const request = crypto.createExportRequest(session.account, running().rootKey);
  const { sealed, signature, started } = await exportFor(session, request);
  const bundle = request.open(signature, sealed, started);
  expect(new TextDecoder().decode(bundle)).toContain(marker);
  // What the app does once the platform took the file.
  request.dispose();
  sealed.fill(0);
  bundle.fill(0);

  expect(await inCoreMemory(needle)).toBeLessThanOrEqual(before);
});

test("an export that fails after its chunks opened leaves no copy of its records in the client core's memory", async () => {
  const { session, needle, before } = await markedAccount("failed.e2e");
  const request = crypto.createExportRequest(session.account, running().rootKey);
  const { sealed, signature, started } = await exportFor(session, request);
  // Every chunk opens, then the byte after the last one fails the answer.
  const extended = new Uint8Array(sealed.length + 1);
  extended.set(sealed);
  expect(() => request.open(signature, extended, started)).toThrow("malformed");
  request.dispose();
  sealed.fill(0);
  extended.fill(0);

  expect(await inCoreMemory(needle)).toBeLessThanOrEqual(before);
});

test("an export answer does not open for another request", async () => {
  const { session } = await newAccount();
  const one = crypto.createExportRequest(session.account, running().rootKey);
  const other = crypto.createExportRequest(session.account, running().rootKey);
  let signature: string | undefined;
  const exporting = createApiClient({
    baseUrl: running().url,
    signer: (input) => {
      signature = session.signRequest(input, systemClock());
      return signature;
    },
    allowCleartextSigning: true,
  });
  const answer = await exporting.post("/identity/accounts/{account}/export", {
    path: { account: session.accountText },
    body: one.body(),
  });
  if (!answer.ok || answer.data.bytes === undefined || signature === undefined) {
    throw new Error("no export");
  }
  expect(() =>
    other.open(signature ?? "", answer.data.bytes ?? new Uint8Array(), systemClock()),
  ).toThrow("wrong_signer");
});

test("the root key deletes the account, and a deletion signed again gets the same time", async () => {
  const { rootKey, session, client } = await newAccount();
  const unsigned = createApiClient({ baseUrl: running().url });
  const path = { account: session.accountText };

  const first = await unsigned.post("/identity/accounts/{account}/deletion", {
    path,
    body: rootKey.deleteAccount(session.account, running().rootKey, systemClock()).body,
  });
  if (!first.ok) throw new Error(first.error.message);
  expect(first.status).toBe(202);
  expect(first.data.account).toBe(session.accountText);

  // A retry is signed anew, as after a lost answer, and the hub answers it
  // with the deletion it recorded.
  const again = await unsigned.post("/identity/accounts/{account}/deletion", {
    path,
    body: rootKey.deleteAccount(session.account, running().rootKey, unixSeconds(systemClock() + 1))
      .body,
  });
  if (!again.ok) throw new Error(again.error.message);
  expect(again.status).toBe(200);
  expect(again.data.deleted_at).toBe(first.data.deleted_at);

  // The device key acts no more.
  const read = await client.get("/profiles/me");
  expect(read.ok).toBe(false);
  if (!read.ok) expect(read.error.kind === "problem" && read.error.is("wrong_signer")).toBe(true);
});

test("a deletion for another hub is refused and deletes nothing", async () => {
  const { rootKey, session, client } = await newAccount();
  const otherHub = crypto.generateRootKey();
  const refused = await createApiClient({ baseUrl: running().url }).post(
    "/identity/accounts/{account}/deletion",
    {
      path: { account: session.accountText },
      body: rootKey.deleteAccount(session.account, otherHub.verifyingKey, systemClock()).body,
    },
  );
  otherHub.dispose();
  expect(refused.ok).toBe(false);
  if (!refused.ok) {
    expect(refused.error.kind === "problem" && refused.error.is("wrong_audience")).toBe(true);
  }
  const read = await client.get("/profiles/me");
  expect(read.ok || (read.error.kind === "problem" && read.error.is("profile_not_found"))).toBe(
    true,
  );
});
