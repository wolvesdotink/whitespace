// How the keys of an organisation come about and go from device to device,
// against the real hub.

import { randomBytes } from "node:crypto";
import type { FetchFunction } from "@whitespace/api-client";
import {
  compareCode,
  loadCrypto,
  MemorySecretStore,
  OrganisationKeys,
  preparePost,
  publishPost,
  type SecretStore,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, clientOf, withSecondDevice } from "./accounts.ts";
import { Drafts } from "./drafts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { png } from "./png.ts";

let crypto: WhitespaceCrypto;
let hub: TestHub;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({ env: { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" } });
});

afterAll(stopAllHubs);

interface Person {
  readonly account: string;
  readonly code: string;
  readonly session: Account["session"];
  readonly client: Account["client"];
  readonly store: SecretStore;
  /** The keys as a start of the app finds them, on the first device or the second. */
  readonly keys: (fetch?: FetchFunction, device?: Account, store?: SecretStore) => OrganisationKeys;
  readonly second: Account;
}

async function person(): Promise<Person> {
  const { first, second, viewer } = await withSecondDevice(crypto, hub);
  const { account, accountText } = first.session;
  const rootKey = viewer.pinnedRootKey(account);
  if (rootKey === null) throw new Error("no root key");
  const store = new MemorySecretStore();
  return {
    account: accountText,
    code: compareCode(crypto, rootKey),
    session: first.session,
    client: first.client,
    store,
    keys: (fetch, { session } = first, kept = store) =>
      new OrganisationKeys({
        crypto,
        store: kept,
        clientOf: (by) => clientOf(hub, by, fetch),
        session,
        viewer: async () => {
          const own = crypto.createViewerState(hub.rootKey);
          own.pinOwnRootKey(account, rootKey);
          return own;
        },
      }),
    second,
  };
}

function done<T>(answer: { ok: true; data: T } | { ok: false; error: Error }): T {
  if (!answer.ok) throw answer.error;
  return answer.data;
}

/** An organisation of `owner` in which `member` has `role`. */
async function organisation(owner: Person, member: Person, role: "editor" | "owner") {
  const creation_key = randomBytes(16).toString("hex");
  const made = done(
    await owner.client.post("/organisations", { body: { creation_key, name: "North" } }),
  );
  await join(made.id, owner, member, role);
  return made.id;
}

async function join(id: string, owner: Person, member: Person, role: "editor" | "owner") {
  const path = { id };
  const invited = done(
    await owner.client.post("/organisations/{id}/invitations", {
      path,
      body: { account: member.account, role },
    }),
  );
  done(
    await member.client.post("/organisations/{id}/invitations/{invitation_id}/accept", {
      path: { ...path, invitation_id: invited.id },
    }),
  );
}

/** The hub's answer to a device for which it keeps no share. */
const noShares = () =>
  new Response(JSON.stringify({ shares: [] }), { headers: { "Content-Type": "application/json" } });

/** Something that one call gives and another waits for. */
function signal() {
  let give = () => {};
  const given = new Promise<void>((resolve) => {
    give = resolve;
  });
  return { give, given };
}

/** Runs `instead` in the place of the first request whose address has `path`. */
function once(path: string, instead: (send: () => Promise<Response>) => Promise<Response>) {
  let ran = false;
  const fetching: FetchFunction = (input, init) => {
    const send = () => fetch(input, init);
    if (ran || !new Request(input, init).url.includes(path)) return send();
    ran = true;
    return instead(send);
  };
  return fetching;
}

test("a member's device gets the key once an owner compared the code, and others of theirs follow", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  const keys = owner.keys();
  expect(await keys.setUp(org)).toBe("done");
  expect((await keys.receive(org)).held).toEqual(["voice", "root"]);

  expect((await editor.keys().receive(org)).held).toEqual([]);
  const member = async () => {
    const found = (await keys.members(org)).find(({ account }) => account === editor.account);
    if (found === undefined) throw new Error("the editor is not listed");
    return found;
  };
  const listed = await member();
  expect(listed).toMatchObject({ code: editor.code, confirmed: "no" });
  expect(await keys.share(org, "voice", listed.devices)).toBe("unconfirmed");
  // Their root key is another one than the person compared.
  await keys.confirm(org, editor.account, owner.code, "voice");
  expect((await member()).confirmed).toBe("other_code");
  expect(await keys.share(org, "voice", listed.devices)).toBe("unconfirmed");
  expect((await editor.keys().receive(org)).held).toEqual([]);

  await keys.confirm(org, editor.account, editor.code, "voice");
  expect(await keys.share(org, "voice", listed.devices)).toBe("shared");
  expect((await editor.keys().receive(org)).held).toEqual(["voice"]);
  const voice = await editor.keys().voice(org);
  expect(voice?.session.accountText).toBe(org);
  expect((voice?.createdAt ?? 1) % 60).toBe(0);
  // A new start of the app reads it from the device, and nobody else can.
  expect((await editor.keys().read(org)).held).toEqual(["voice"]);
  const other = editor.keys(undefined, editor.second, editor.store);
  expect((await other.read(org)).held).toEqual([]);

  const second = editor.keys(undefined, editor.second, new MemorySecretStore());
  await second.receive(org);
  const { confirmed, devices } = await member();
  expect(confirmed).toBe("voice");
  const waiting = devices.filter(({ holds }) => holds.length === 0);
  expect(waiting).toHaveLength(1);
  expect(await owner.keys().share(org, "voice", waiting)).toBe("shared");
  expect((await second.receive(org)).held).toEqual(["voice"]);

  // The hub keeps nothing for either any more. Only the root key outlasts that.
  for (const { client } of [editor, owner]) {
    const query = { organisation: org };
    const { shares } = done(await client.get("/identity/key-shares", { query }));
    for (const share of shares) {
      const key_id = Buffer.from(share, "base64url").subarray(22, 54).toString("hex");
      done(await client.delete("/identity/key-shares", { query: { ...query, key_id } }));
    }
  }
  expect(await editor.keys().voice(org)).toBeNull();
  expect((await editor.keys().read(org)).held).toEqual([]);
  expect((await keys.receive(org)).held).toEqual(["root"]);
  expect([await keys.holdsRootKey(), await editor.keys().holdsRootKey()]).toEqual([true, false]);
  expect(await keys.holdsRootKey(org)).toBe(true);
  expect(await keys.holdsRootKey("0".repeat(32))).toBe(false);
}, 60_000);

test("an editor's device publishes a photo with the voice of the organisation", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  // Only an organisation with a public page publishes.
  const path = { id: org };
  const legal_notice = { entity: "North", address: "1 Hill Road", contact: "mail@north.example" };
  const website = `https://n${org.slice(0, 8)}.example`;
  done(await owner.client.put("/organisations/{id}/legal-notice", { path, body: legal_notice }));
  done(await owner.client.put("/organisations/{id}/website", { path, body: { website } }));
  const keys = owner.keys();
  await keys.setUp(org);
  await keys.confirm(org, editor.account, editor.code, "voice");
  // Their device says here which key it receives with.
  await editor.keys().receive(org);
  const devices = (await keys.members(org)).flatMap((member) => member.devices);
  expect(await keys.share(org, "voice", devices)).toBe("shared");

  const bytes = png(16, 16, 91);
  const image = {
    contentId: crypto.contentId(bytes),
    size: bytes.length,
    mediaType: "image/png",
    width: 16,
    height: 16,
    aspectRatio: 1,
    altText: "A square.",
  } as const;
  const draft = preparePost(crypto, {
    organisation: org,
    blocks: [
      { kind: "text", text: "North opens." },
      { kind: "image", image },
    ],
    language: "en",
  });
  if (!draft.ok) throw new Error(draft.fault.code);
  const drafts = new Drafts();
  const result = await publishPost({
    crypto,
    session: editor.session,
    client: editor.client,
    voice: (id) => editor.keys().voice(id),
    clock: systemClock,
    pending: drafts.put(draft.pending),
    bytes: async () => bytes,
    save: drafts.save,
  });
  expect(result).toMatchObject({ kind: "published" });
  const read = { path: { account: org } };
  const { posts } = done(await owner.client.get("/posts/by-account/{account}", read));
  expect(posts).toHaveLength(1);
}, 60_000);

test("somebody who left and came back is confirmed anew", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  const keys = owner.keys();
  await keys.setUp(org);
  const confirmed = async () =>
    (await keys.members(org)).find(({ account }) => account === editor.account)?.confirmed;
  await editor.keys().receive(org);
  await keys.confirm(org, editor.account, editor.code, "voice");
  expect(await confirmed()).toBe("voice");
  const path = { id: org, account: editor.account };
  done(await owner.client.delete("/organisations/{id}/members/{account}", { path }));
  expect(await confirmed()).toBeUndefined();
  await join(org, owner, editor, "editor");
  await editor.keys().receive(org);
  expect(await confirmed()).toBe("no");
}, 60_000);

test("a set-up keeps its keys while the device asks for its shares", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  // Each call gets its answer before the set-up, and goes on with it later.
  const asking = async () => {
    const [asked, answered] = [signal(), signal()];
    const late = once("/identity/key-shares", async () => {
      asked.give();
      await answered.given;
      return noShares();
    });
    const received = owner.keys(late).receive(org);
    await asked.given;
    return () => {
      answered.give();
      return received;
    };
  };
  const [during, after] = [await asking(), await asking()];
  const overlapped = once("/identity/accounts", async (send) => {
    const answer = await send();
    await during();
    return answer;
  });
  expect(await owner.keys(overlapped).setUp(org)).toBe("done");
  expect((await after()).held).toEqual(["voice", "root"]);
  expect((await owner.keys().receive(org)).held).toEqual(["voice", "root"]);
}, 60_000);

test("a set-up that breaks off goes on with the same keys", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  const kept = async () =>
    new TextDecoder().decode((await owner.store.get("organisation-keys")) ?? undefined);
  const offline = once("/identity/accounts", () => Promise.reject(new TypeError("offline")));
  await expect(owner.keys(offline).setUp(org)).rejects.toMatchObject({ kind: "network" });
  const first = JSON.parse(await kept()).organisations[org].rootKey;
  expect(await owner.keys().read(org)).toMatchObject({ held: [], unfinished: true });
  // Whatever the hub answers now, the keys stay.
  await owner.keys(once("/identity/key-shares", async () => noShares())).receive(org);

  // The hub takes the keys this time, and the answer is lost.
  const lost = once("/identity/accounts", async (send) => {
    await send();
    throw new TypeError("lost");
  });
  await expect(owner.keys(lost).setUp(org)).rejects.toMatchObject({ kind: "network" });
  expect(await owner.keys().receive(org)).toEqual({
    held: ["voice", "root"],
    damaged: [],
    unfinished: false,
    replacing: false,
  });
  expect(JSON.parse(await kept()).organisations[org].rootKey).toBe(first);
}, 60_000);

test("of two owners who set up at once, the second one's keys go and the first one lets them in", async () => {
  const [first, second] = [await person(), await person()];
  const org = await organisation(first, second, "owner");
  const overtaken = once("/identity/accounts", async (send) => {
    expect(await first.keys().setUp(org)).toBe("done");
    return send();
  });
  expect(await second.keys(overtaken).setUp(org)).toBe("other_owner");
  expect(await second.keys().read(org)).toMatchObject({ held: [], unfinished: false });

  await second.keys().receive(org);
  const keys = first.keys();
  const listed = (await keys.members(org)).find(({ account }) => account === second.account);
  const devices = listed?.devices ?? [];
  await keys.confirm(org, second.account, second.code, "voice");
  expect(await keys.share(org, "voice", devices)).toBe("shared");
  // That they are an owner, the person has not confirmed.
  expect(await keys.share(org, "root", devices)).toBe("unconfirmed");
  expect((await second.keys().receive(org)).held).toEqual(["voice"]);
  expect(await second.keys().setUp(org)).toBe("other_owner");
  expect((await second.keys().read(org)).held).toEqual(["voice"]);

  await keys.confirm(org, second.account, second.code, "root");
  expect(await keys.share(org, "root", devices)).toBe("shared");
  expect((await second.keys().receive(org)).held).toEqual(["voice", "root"]);
}, 60_000);

test("after somebody left, an owner replaces the voice key for those they confirmed", async () => {
  const [owner, editor, gone] = [await person(), await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  await join(org, owner, gone, "editor");
  const keys = owner.keys();
  await keys.setUp(org);
  for (const { account, code, keys: theirs } of [editor, gone]) {
    await theirs().receive(org);
    await keys.confirm(org, account, code, "voice");
    const listed = (await keys.members(org)).find((member) => member.account === account);
    expect(await keys.share(org, "voice", listed?.devices ?? [])).toBe("shared");
    expect((await theirs().receive(org)).held).toEqual(["voice"]);
  }
  expect(await keys.dueSince(org)).toBeNull();
  const path = { id: org, account: gone.account };
  done(await owner.client.delete("/organisations/{id}/members/{account}", { path }));
  expect(await keys.dueSince(org)).not.toBeNull();
  const voice = async ({ store }: Person): Promise<string> => {
    const kept = new TextDecoder().decode((await store.get("organisation-keys")) ?? undefined);
    return JSON.parse(kept).organisations[org].keys.voice.key;
  };
  const old = await voice(owner);

  // It breaks off before the old key ends, and the device keeps both.
  const offline = once("/voice-key/revocations", () => Promise.reject(new TypeError("offline")));
  await expect(owner.keys(offline).replace(org)).rejects.toMatchObject({ kind: "network" });
  expect(await keys.read(org)).toMatchObject({ held: ["voice", "root"], replacing: true });
  const next = await voice(owner);
  expect(next).not.toBe(old);

  expect(await keys.replace(org)).toBe("done");
  expect(await keys.read(org)).toMatchObject({ held: ["voice", "root"], replacing: false });
  expect(await voice(owner)).toBe(next);
  expect((await editor.keys().receive(org)).held).toEqual(["voice"]);
  expect(await voice(editor)).toBe(next);
  expect(await voice(gone)).toBe(old);
  expect(await keys.dueSince(org)).toBeNull();

  // The device asks for its shares when the hub took the next key but has no share of it yet.
  const between = once("/identity/key-shares/", async (send) => {
    await owner.keys().receive(org);
    return send();
  });
  expect(await owner.keys(between).replace(org)).toBe("done");
  expect((await keys.read(org)).held).toEqual(["voice", "root"]);
}, 60_000);

test("of two owners who replace the voice key at once, the second one's goes", async () => {
  const [first, second] = [await person(), await person()];
  const org = await organisation(first, second, "owner");
  const keys = first.keys();
  await keys.setUp(org);
  await second.keys().receive(org);
  await keys.confirm(org, second.account, second.code, "root");
  const listed = (await keys.members(org)).find(({ account }) => account === second.account);
  for (const kind of ["voice", "root"] as const) await keys.share(org, kind, listed?.devices ?? []);
  await second.keys().receive(org);
  const overtaken = once("/voice-key/approval", async (send) => {
    expect(await first.keys().replace(org)).toBe("done");
    return send();
  });
  await expect(second.keys(overtaken).replace(org)).rejects.toMatchObject({ kind: "problem" });
  expect(await second.keys().replace(org)).toBe("other_owner");
  expect(await second.keys().receive(org)).toMatchObject({
    held: ["voice", "root"],
    replacing: false,
  });
}, 60_000);

test("a device says that a key did not open, and gets it again", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  const keys = owner.keys();
  await keys.setUp(org);
  await editor.keys().receive(org);
  const share = async () => {
    const listed = (await keys.members(org)).find(({ account }) => account === editor.account);
    const devices = listed?.devices ?? [];
    expect(devices.map(({ holds }) => holds)).toEqual([[]]);
    return keys.share(org, "voice", devices);
  };
  await keys.confirm(org, editor.account, editor.code, "voice");
  await share();
  const altered = once("/identity/key-shares", async (send) => {
    const { shares } = await (await send()).json();
    const body = JSON.stringify({ shares: [shares[0].slice(0, -4).concat("AAAA")] });
    return new Response(body, { headers: { "Content-Type": "application/json" } });
  });
  const damaged = { held: [], damaged: ["voice"], unfinished: false, replacing: false };
  expect(await editor.keys(altered).receive(org)).toEqual(damaged);
  // Also after a new start, until it comes again.
  expect(await editor.keys().receive(org)).toEqual(damaged);
  await share();
  expect(await editor.keys().receive(org)).toMatchObject({ held: ["voice"], damaged: [] });
}, 60_000);
