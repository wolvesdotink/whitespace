// How the keys of an organisation come about and go from device to device, and
// what holds that was signed for it, against the real hub.

import { randomBytes } from "node:crypto";
import type { FetchFunction } from "@whitespace/api-client";
import {
  compareCode,
  type KeyKind,
  loadCrypto,
  MemorySecretStore,
  OrganisationKeys,
  preparePost,
  publishPost,
  type RootKey,
  readTermsOf,
  type SecretStore,
  signTermsOf,
  systemClock,
  type ViewerInUse,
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
  readonly root: RootKey;
}

async function person(): Promise<Person> {
  const { first, second, viewer, root } = await withSecondDevice(crypto, hub);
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
        hubRootKey: hub.rootKey,
        viewer: async () => {
          const own = crypto.createViewerState(hub.rootKey);
          own.pinOwnRootKey(account, rootKey);
          return own;
        },
      }),
    second,
    root,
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

/** Gives `id` a public page. The test hub counts its website as proven for two weeks. */
async function nameWebsite(id: string, owner: Person) {
  const path = { id };
  const legal_notice = { entity: "North", address: "1 Hill Road", contact: "mail@north.example" };
  const website = `https://n${id.slice(0, 8)}.example`;
  done(await owner.client.put("/organisations/{id}/legal-notice", { path, body: legal_notice }));
  done(await owner.client.put("/organisations/{id}/website", { path, body: { website } }));
}

/** Lets `other` speak, and with `root` also shut others out. */
async function trust(
  org: string,
  owner: Person,
  other: Person,
  kinds: readonly KeyKind[] = ["voice", "root"],
) {
  const keys = owner.keys();
  await other.keys().receive(org);
  await keys.confirm(org, other.account, other.code, "root");
  const listed = (await keys.members(org)).find(({ account }) => account === other.account);
  for (const kind of kinds) {
    expect(await keys.share(org, kind, listed?.devices ?? [])).toBe("shared");
  }
}

/** Gives `org` the next root key that the device has for it. */
const change = async (
  keys: OrganisationKeys,
  org: string,
  how: "planned" | "lost",
  viewer?: ViewerInUse,
) => keys.changeRootKey(org, how, await keys.nextCode(org), viewer);

/** The code of the root key that counts for this device, or `null` if it keeps none. */
async function codeOf(keys: OrganisationKeys, org: string) {
  const rootKey = (await keys.rootKeys()).get(org);
  return rootKey === undefined ? null : compareCode(crypto, rootKey);
}

/** A reading state that is in use, in which `rootKey` counts, and the code that counts there later. */
function reading(org: string, rootKey: Uint8Array) {
  const state = crypto.createViewerState(hub.rootKey);
  const id = Buffer.from(org, "hex");
  state.pinOwnRootKey(id, rootKey);
  return { inUse: () => state, code: () => compareCode(crypto, state.pinnedRootKey(id) ?? id) };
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
  await nameWebsite(org, owner);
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
    asked: null,
    changing: false,
  });
  expect(JSON.parse(await kept()).organisations[org].rootKey).toBe(first);
}, 60_000);

test("of two owners who set up at once, the second one's keys go and the first one lets them in", async () => {
  const [first, second] = [await person(), await person()];
  const org = await organisation(first, second, "owner");
  for (const why of ["follow", "member"] as const) await second.keys().keep([org], why);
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
  // They still follow it after they left.
  await second.keys().forget(org, "member");
  expect(await codeOf(second.keys(), org)).toBe(await codeOf(keys, org));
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
  await trust(org, first, second);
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
  const damaged = { held: [], damaged: ["voice"] };
  expect(await editor.keys(altered).receive(org)).toMatchObject(damaged);
  // Also after a new start, until it comes again.
  expect(await editor.keys().receive(org)).toMatchObject(damaged);
  await share();
  expect(await editor.keys().receive(org)).toMatchObject({ held: ["voice"], damaged: [] });
}, 60_000);

test("the devices of owners, members and followers follow a planned change of the root key", async () => {
  const [owner, other, reader] = [await person(), await person(), await person()];
  const org = await organisation(owner, other, "owner");
  // While nobody set the organisation up, there is nothing to keep.
  await reader.keys().keep([org], "follow");
  expect(await codeOf(reader.keys(), org)).toBeNull();
  const keys = owner.keys();
  await keys.setUp(org);
  await reader.keys().keep([org], "member");
  const first = await codeOf(keys, org);
  expect(await codeOf(reader.keys(), org)).toBe(first);
  await trust(org, owner, other);
  await other.keys().receive(org);

  const next = await keys.nextCode(org);
  expect(next).not.toBe(first);
  // It is the same after a new start of the app.
  expect(await owner.keys().nextCode(org)).toBe(next);
  expect(await change(keys, org, "planned")).toBe("done");
  expect(await codeOf(keys, org)).toBe(next);
  expect(await keys.receive(org)).toMatchObject({ held: ["voice", "root"], changing: false });
  expect((await keys.voice(org))?.session.accountText).toBe(org);

  // The other owner had the old root key, with which nobody signs any more.
  expect(await other.keys().receive(org)).toMatchObject({ held: ["voice"], damaged: [] });
  expect(await codeOf(other.keys(), org)).toBe(next);
  expect(await change(other.keys(), org, "planned")).toBe("other_owner");
  await trust(org, owner, other);
  expect((await other.keys().receive(org)).held).toEqual(["voice", "root"]);
  expect(await change(other.keys(), org, "planned")).toBe("done");

  // Both changes at once, and nobody is asked.
  await reader.keys().refresh(org);
  const last = await codeOf(other.keys(), org);
  expect(last).not.toBe(next);
  expect(await codeOf(reader.keys(), org)).toBe(last);
  expect((await reader.keys().read(org)).asked).toBeNull();
}, 60_000);

test("an owner takes the root key back from a thief, and everybody else is asked once", async () => {
  const [owner, thief, other, reader] = [
    await person(),
    await person(),
    await person(),
    await person(),
  ];
  const org = await organisation(owner, thief, "owner");
  await join(org, owner, other, "owner");
  await nameWebsite(org, owner);
  await owner.keys().setUp(org);
  for (const { keys } of [thief, other]) await keys().receive(org);
  await trust(org, owner, thief);
  await trust(org, owner, other);
  for (const { keys } of [thief, other]) await keys().receive(org);
  await reader.keys().keep([org], "follow");
  expect(await change(thief.keys(), org, "planned")).toBe("done");
  await reader.keys().refresh(org);
  await other.keys().receive(org);
  const stolen = await codeOf(thief.keys(), org);
  expect(await codeOf(reader.keys(), org)).toBe(stolen);

  const code = await owner.keys().nextCode(org);
  expect(await change(owner.keys(), org, "planned")).toBe("other_owner");
  // The hub takes the change, and the answer is lost.
  const lost = once("/root-key-changes", async (send) => {
    expect((await send()).status).toBe(201);
    throw new TypeError("lost");
  });
  const breaks = change(owner.keys(lost), org, "lost");
  await expect(breaks).rejects.toMatchObject({ kind: "network" });
  expect(await owner.keys().read(org)).toMatchObject({ changing: true, asked: null });
  // The next start finds that it is through.
  const taken = { held: ["voice", "root"], changing: false, asked: null };
  const posts = reading(org, (await owner.keys().rootKeys()).get(org) ?? new Uint8Array());
  expect(await owner.keys().receive(org, posts.inUse)).toMatchObject(taken);
  expect(posts.code()).toBe(code);
  expect(await codeOf(owner.keys(), org)).toBe(code);
  // Whoever asks for it again after that gets no second change.
  expect(await owner.keys().changeRootKey(org, "lost", code)).toBe("done");
  expect(await owner.keys().read(org)).toMatchObject(taken);
  expect(await codeOf(owner.keys(), org)).toBe(code);

  // Until the person compared the code, the root key before counts.
  await reader.keys().refresh(org);
  expect((await reader.keys().read(org)).asked).toEqual({
    code,
    declined: false,
    replacedAt: expect.any(Number),
  });
  expect(await codeOf(reader.keys(), org)).toBe(stolen);
  await reader.keys().decline(org);
  await reader.keys().refresh(org);
  expect((await reader.keys().read(org)).asked).toMatchObject({ code, declined: true });
  expect(await reader.keys().agree(org, stolen ?? "")).toBe(false);
  expect(await reader.keys().agree(org, code)).toBe(true);
  await reader.keys().refresh(org);
  expect((await reader.keys().read(org)).asked).toBeNull();
  expect(await codeOf(reader.keys(), org)).toBe(code);

  // So it is for the owners, whose new share waits meanwhile.
  await trust(org, owner, other);
  const asked = { code, declined: false };
  expect(await other.keys().receive(org)).toMatchObject({ asked, damaged: [] });
  expect(await change(other.keys(), org, "planned")).toBe("asked");
  expect(await other.keys().agree(org, code)).toBe(true);
  expect((await other.keys().read(org)).held).toEqual(["voice"]);
  expect((await other.keys().receive(org)).held).toEqual(["voice", "root"]);

  // Whoever comes now has nothing to compare it with.
  const newcomer = await person();
  await newcomer.keys().keep([org], "follow");
  expect((await newcomer.keys().read(org)).asked).toBeNull();
  expect(await codeOf(newcomer.keys(), org)).toBe(code);
}, 60_000);

test("an owner who said no to a replacement makes another one, which followers are asked about", async () => {
  const [owner, thief, reader] = [await person(), await person(), await person()];
  const org = await organisation(owner, thief, "owner");
  await nameWebsite(org, owner);
  await owner.keys().setUp(org);
  // A page of the hub can name one twice.
  expect([...(await reader.keys().keep([org, org], "follow"))]).toEqual([org]);
  const path = `/directory/accounts/${org}/root-key`;
  const earlier = await (await fetch(hub.url + path)).text();
  const first = (await owner.keys().rootKeys()).get(org) ?? new Uint8Array();
  // From a device that never asked for a share.
  expect(await change(thief.keys(), org, "lost")).toBe("done");
  const stolen = (await thief.keys().rootKeys()).get(org) ?? new Uint8Array();
  const code = await owner.keys().nextCode(org);
  expect(await change(owner.keys(), org, "lost")).toBe("asked");
  expect(await owner.keys().open()).toEqual([org]);
  await owner.keys().decline(org);
  expect(await owner.keys().open()).toEqual([]);
  // The new key takes the place of the one that the directory shows, whichever it is.
  const sent: Buffer[] = [];
  const before: FetchFunction = async (input, init) => {
    const request = new Request(input, init);
    if (request.url.endsWith(path))
      return new Response(earlier, { headers: { "Content-Type": "application/json" } });
    if (!request.url.endsWith("/root-key-changes")) return fetch(request);
    sent.push(Buffer.from((await request.json()).change, "base64url"));
    throw new TypeError("offline");
  };
  await expect(change(owner.keys(before), org, "lost")).rejects.toMatchObject({
    kind: "network",
  });
  expect([first, stolen].map((key) => sent[0]?.includes(Buffer.from(key)))).toEqual([true, false]);
  const posts = reading(org, first);
  expect(await change(owner.keys(), org, "lost", posts.inUse)).toBe("done");
  expect(posts.code()).toBe(code);
  expect(await owner.keys().receive(org)).toMatchObject({ held: ["voice", "root"], asked: null });
  await reader.keys().refresh(org);
  expect((await reader.keys().read(org)).asked).toMatchObject({ code, declined: false });
}, 60_000);

test("whoever comes after a change of the root key gets the voice key that went on", async () => {
  const [owner, late] = [await person(), await person()];
  const org = await organisation(owner, late, "editor");
  await nameWebsite(org, owner);
  await owner.keys().setUp(org);
  expect(await change(owner.keys(), org, "planned")).toBe("done");
  await trust(org, owner, late, ["voice"]);
  expect(await late.keys().receive(org)).toMatchObject({ held: ["voice"], damaged: [] });
}, 60_000);

test("the own account is no organisation, whatever the hub lists", async () => {
  const own = await person();
  for (const call of [() => own.keys().refresh(own.account), () => own.keys().setUp(own.account)]) {
    await expect(call()).rejects.toMatchObject({ code: "invalid_input" });
  }
  expect((await own.keys().keep([own.account, "none"], "follow")).size).toBe(0);
  expect(await own.store.get("organisation-keys")).toBeNull();
}, 60_000);

test("a set-up that broke off ends once another owner's root key was replaced", async () => {
  const [first, second] = [await person(), await person()];
  const org = await organisation(first, second, "owner");
  await nameWebsite(org, first);
  const offline = once("/identity/accounts", () => Promise.reject(new TypeError("offline")));
  await expect(second.keys(offline).setUp(org)).rejects.toMatchObject({ kind: "network" });
  await first.keys().setUp(org);
  expect(await change(first.keys(), org, "lost")).toBe("done");
  expect(await second.keys().setUp(org)).toBe("other_owner");
  expect(await second.keys().read(org)).toMatchObject({ held: [], unfinished: false });
}, 60_000);

test("an owner makes another root key once the one made here was replaced", async () => {
  const [owner, other] = [await person(), await person()];
  const org = await organisation(owner, other, "owner");
  await nameWebsite(org, owner);
  await owner.keys().setUp(org);
  const past = await owner.keys().nextCode(org);
  // The hub has the change, and the device does not hear that it is through.
  const cut = once("/identity/receiving-key", () => Promise.reject(new TypeError("cut")));
  await expect(change(owner.keys(cut), org, "planned")).rejects.toMatchObject({
    kind: "network",
  });
  expect(await change(other.keys(), org, "lost")).toBe("done");
  await owner.keys().refresh(org);
  expect(await owner.keys().read(org)).toMatchObject({ changing: false });
  await owner.keys().decline(org);
  expect(await owner.keys().changeRootKey(org, "lost", past)).toBe("other_owner");
  expect(await owner.keys().nextCode(org)).not.toBe(past);
  expect(await change(owner.keys(), org, "lost")).toBe("done");
}, 60_000);

test("a damaged entry is lost, and one that the store cannot read stays", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  await owner.keys().setUp(org);
  await editor.keys().keep([org], "member");
  const name = "organisation-keys";
  const whole = await editor.store.get(name);
  const failing: SecretStore = {
    get: () => Promise.reject(new Error("busy")),
    set: (...at) => editor.store.set(...at),
    delete: (...at) => editor.store.delete(...at),
    replace: (...at) => editor.store.replace(...at),
  };
  const busy = editor.keys(undefined, undefined, failing);
  await expect(busy.keep([org], "follow")).rejects.toThrow("busy");
  expect(await editor.store.get(name)).toEqual(whole);

  const { device, organisations } = JSON.parse(new TextDecoder().decode(whole ?? undefined));
  const beside = (entry: object) =>
    JSON.stringify({ device, organisations: { ...organisations, ["0".repeat(32)]: entry } });
  for (const [text, left] of [
    [beside({ keys: 1 }), [org]],
    [beside({ ...organisations[org], rootKey: "?" }), [org]],
    ["{", []],
    ["null", []],
  ] as const) {
    await editor.store.set(name, new TextEncoder().encode(text));
    expect([...(await editor.keys().rootKeys()).keys()]).toEqual(left);
  }
}, 60_000);

test("a device forgets the root key once the person neither follows nor belongs to the organisation", async () => {
  const [owner, editor] = [await person(), await person()];
  const org = await organisation(owner, editor, "editor");
  const code = async () => codeOf(editor.keys(), org);
  await owner.keys().setUp(org);
  await trust(org, owner, editor, ["voice"]);
  for (const why of ["follow", "member"] as const) await editor.keys().keep([org], why);
  expect((await editor.keys().receive(org)).held).toEqual(["voice"]);
  const known = await code();
  expect(known).not.toBeNull();
  await editor.keys().forget(org, "member");
  expect((await editor.keys().read(org)).held).toEqual([]);
  expect(await code()).toBe(known);
  await editor.keys().forget(org, "follow");
  expect(await code()).toBeNull();

  // Whoever belongs to it keeps it without a follow.
  for (const why of ["follow", "member"] as const) await editor.keys().keep([org], why);
  await editor.keys().forget(org, "follow");
  expect(await code()).toBe(known);
}, 60_000);

test("terms hold for whoever stays after an account that signed them is deleted", async () => {
  const [signer, stays, author] = [await person(), await person(), await person()];
  const org = await organisation(signer, stays, "owner");
  await nameWebsite(org, signer);
  expect(await signer.keys().setUp(org)).toBe("done");
  const query = { organisation: org };
  const everyone = { requests_from: "everyone" } as const;
  done(await signer.client.put("/collaborations/requests-from", { query, body: everyone }));
  const creation_key = randomBytes(16).toString("hex");
  const asked = { account: org, title: "A walk", brief: "Ten photos.", creation_key };
  const { id } = done(await author.client.post("/collaborations/requests", { body: asked }));
  done(await signer.client.post("/collaborations/requests/{id}/accept", { path: { id }, query }));
  const last_day = Math.floor(systemClock() / 86_400) + 14;
  const part = { kind: "post", by: "first", shows: "The pier.", last_day } as const;
  const terms = {
    ...({ number: 1, owner: "first", title: "A walk", agreed: "", note: "" } as const),
    ...{ answer_days: 7, change_rounds: 1, public_days: 90, shares_figures: false, parts: [part] },
  };
  done(
    await author.client.post("/collaborations/requests/{id}/terms", { path: { id }, body: terms }),
  );
  const read = async ({ account, client }: Person, organisation?: string) => {
    const viewer = crypto.createViewerState(hub.rootKey);
    const of = organisation === undefined ? { account } : { account, organisation };
    const answer = await readTermsOf({ client, crypto, viewer, request: id, ...of });
    if (!answer.ok) throw answer.error;
    return answer.read;
  };
  for (const [who, organisation] of [[author], [signer, org]] as const) {
    const { side, versions } = await read(who, organisation);
    const [version] = versions;
    if (version === undefined) throw new Error("no version");
    const { client, session } = who;
    const as = { client, session, request: id, side, version, signedAt: systemClock() };
    expect(await signTermsOf(organisation === undefined ? as : { ...as, organisation })).toEqual({
      ok: true,
    });
  }
  const remove = async ({ account, client, session, root }: Person) =>
    done(
      await client.post("/identity/accounts/{account}/deletion", {
        path: { account },
        body: root.deleteAccount(session.account, hub.rootKey, systemClock()).body,
      }),
    );

  await remove(signer);
  const signatures = { first: "verified", second: "gone" };
  expect(await read(author)).toMatchObject({ holds: 1, versions: [{ signatures }] });
  // The organisation itself has nobody left whose signature a device can check.
  expect(await read(stays, org)).toMatchObject({ holds: null, versions: [{ signatures }] });
  // Then only the hub would say that anybody signed.
  await remove(author);
  expect(await read(stays, org)).toMatchObject({
    holds: null,
    versions: [{ signatures: { first: "gone", second: "gone" } }],
  });
});
