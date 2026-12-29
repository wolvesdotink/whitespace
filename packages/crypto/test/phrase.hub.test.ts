// Replacing the recovery phrase and blocking a device, against the real hub.

import { ApiProblem, createApiClient, type FetchFunction } from "@whitespace/api-client";
import { fromBase64, toBase64Url } from "../src/bytes.ts";
import {
  AccountRecordChangedError,
  blockDevice,
  createAccount,
  directoryAddresses,
  finalizeAccount,
  type ListedDevice,
  loadCrypto,
  loadRootKey,
  loadSession,
  loadViewerState,
  MemoryMessageStore,
  MemorySecretStore,
  Messages,
  openRootKey,
  prepareReplacement,
  publishStory,
  readAccountRecord,
  readAccountStories,
  readPost,
  readPostComments,
  readReplacements,
  replaceRootKey,
  resealBackups,
  resumeReplacement,
  type SecretStore,
  sendComment,
  signInWithPhrase,
  systemClock,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { listedAsEnded } from "../src/phrase.ts";
import { newAccount } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: "pass" } });
});

afterAll(() => stopAllHubs());

const settings = (store: SecretStore, fetch?: FetchFunction) => ({
  baseUrl: hub.url,
  hubRootKey: hub.rootKey,
  store,
  allowCleartextSigning: true,
  ...(fetch !== undefined && { fetch }),
});

/** A signed-in device's store, or the step at which its sign-in ended. */
async function signIn(phrase: string): Promise<MemorySecretStore | string> {
  const store = new MemorySecretStore();
  const result = await signInWithPhrase(crypto, { ...settings(store), phrase });
  if (!result.ok) return result.step;
  await finalizeAccount(crypto, store, hub.rootKey, result.record);
  return store;
}

/** A replacement of this device that the directory shows. */
const done = {
  ...{ ok: true, at: expect.any(Number), backups: { behind: 0, unverified: 0 } },
  only_openers: false,
};

let accounts = 0;

/** An account with the device that made it and two more, which are new. */
async function threeDevices() {
  const first = new MemorySecretStore();
  const created = await createAccount(crypto, settings(first));
  if (!created.ok) throw new Error(created.step);
  await finalizeAccount(crypto, first, hub.rootKey, created.record);
  const phrase = (await loadRootKey(crypto, first))?.phrase() ?? "";
  const body = { handle: `phrase.replaced${++accounts}`, display_name: "Someone" };
  expect(await created.client.put("/profiles/me", { body })).toMatchObject({ ok: true });
  const [tablet, laptop] = [await signIn(phrase), await signIn(phrase)];
  if (typeof tablet === "string" || typeof laptop === "string") throw new Error("not signed in");
  return { first, tablet, laptop, phrase, next: crypto.generateRootKey().phrase() };
}

async function deviceId(store: SecretStore): Promise<string> {
  const session = await loadSession(crypto, store, hub.rootKey);
  return toHex(session?.deviceKeyId ?? new Uint8Array());
}

/** The entry of the device of `kept` in the list that the device of `store` reads. */
async function listed(store: SecretStore, kept: SecretStore): Promise<ListedDevice[]> {
  const prepared = await prepareReplacement(crypto, settings(store));
  if (!prepared.ok) throw new Error(prepared.step);
  const id = await deviceId(kept);
  return prepared.devices.filter((device) => device.key_id === id);
}

/** What the hub says to a signed read by the device: `ok` or the code. */
async function acts(store: SecretStore): Promise<string | null> {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) return "signed out";
  const client = createApiClient({ ...settings(store), signer: session.signer() });
  const read = await client.get("/profiles/me");
  if (read.ok) return "ok";
  return read.error instanceof ApiProblem ? read.error.read().code : read.error.kind;
}

/** `hub` for every request but the change, for which it calls `instead`. */
const onChange =
  (instead: FetchFunction, rest: FetchFunction = fetch): FetchFunction =>
  (url, init) =>
    (url.endsWith("/root-key-changes") ? instead : rest)(url, init);

/** The browser's fetch, whose cache answers a repeated read of the directory. */
function caching(): FetchFunction {
  const held = new Map<string, Response>();
  return async (url, init) => {
    const kept = init.cache === "reload" ? undefined : held.get(url);
    const response = kept ?? (await fetch(url, init));
    if (url.includes("/directory/")) held.set(url, response.clone());
    return response.clone();
  };
}

const lost = () => Promise.reject(new TypeError("cut"));

/** `rest` until the change is sent, and no answer from then on. */
const cutAtChange = (rest: FetchFunction): FetchFunction => {
  let cut = false;
  return (url, init) => {
    cut ||= url.endsWith("/root-key-changes");
    return cut ? lost() : rest(url, init);
  };
};

/** A store whose write number `failing` rejects, counted from `arm`. */
class FailingStore extends MemorySecretStore {
  #left = 0;
  arm(failing: number) {
    this.#left = failing;
  }
  override replace(...args: Parameters<SecretStore["replace"]>): Promise<boolean> {
    return --this.#left === 0 ? Promise.reject(new Error("full")) : super.replace(...args);
  }
}

/** A store that several tabs share: `overtake` runs once, after the next write of the viewer state. */
class SharedStore extends MemorySecretStore {
  overtake: (() => Promise<unknown>) | null = null;
  override async set(...args: Parameters<SecretStore["set"]>): Promise<void> {
    await super.set(...args);
    const { overtake } = this;
    if (args[0] !== "viewer-state-2" || overtake === null) return;
    this.overtake = null;
    await overtake();
  }
}

async function copyOf<S extends MemorySecretStore>(store: SecretStore, copy: S): Promise<S> {
  const record = await store.get("account");
  if (record !== null) await copy.set("account", record);
  return copy;
}

test.each([
  ["the hub recorded it", 0, () => onChange(lost)],
  [
    "the answer arrived",
    0,
    () => {
      let sent = false;
      const cut: FetchFunction = async (url, init) => {
        sent = true;
        await fetch(url, init);
        return lost();
      };
      return onChange(cut, (url, init) => (sent ? lost() : fetch(url, init)));
    },
  ],
  ["the new root key was in the record", 2, caching],
])(
  "a replacement cut off before %s goes on with the next start",
  async (title, failing, transport) => {
    const { first, tablet, laptop, phrase, next } = await threeDevices();
    const store = await copyOf(first, new FailingStore());
    const keep = await listed(store, tablet);
    store.arm(failing);
    const options = {
      ...settings(store, transport()),
      from: phrase,
      newPhrase: next,
      keep,
      keepOpeners: [],
    };
    const cut = await replaceRootKey(crypto, options).catch((error: Error) => error.message);
    expect(cut).toEqual(failing > 0 ? "full" : expect.objectContaining({ step: "waiting" }));
    expect(await readAccountRecord(store)).toMatchObject({ replacing: true });
    expect(await openRootKey(crypto, store, phrase)).toMatchObject({ ok: true });

    const resumed = await resumeReplacement(crypto, settings(store));
    const own = await readReplacements(crypto, settings(store));
    expect(own).toMatchObject({ kept: [expect.any(Number)] });
    expect(resumed).toEqual({
      ok: true,
      only_openers: false,
      at: own.ok && own.kept[0],
      backups: { behind: 0, unverified: 0 },
    });
    expect(await readAccountRecord(store)).toMatchObject({
      replacing: false,
      rootKey: "phrase_only",
    });
    expect(await resumeReplacement(crypto, settings(store))).toBeNull();
    expect(await openRootKey(crypto, store, next)).toMatchObject({ ok: true });
    expect(await Promise.all([store, tablet, laptop].map(acts))).toEqual([
      "ok",
      "ok",
      "wrong_signer",
    ]);
    // The own feed verifies from the new root key, and what the ended device signed still does.
    const account = (await loadSession(crypto, store, hub.rootKey))?.account ?? new Uint8Array();
    const viewer = await loadViewerState(crypto, store, hub.rootKey);
    const reading = crypto.readPhrase(next);
    expect(viewer?.pinnedRootKey(account)).toEqual(reading.ok && reading.rootKey.verifyingKey);
    // What the hub holds and what each device reads of it is the same in every row.
    if (title !== "the hub recorded it") return;
    const served = await createApiClient(settings(store)).get(
      "/directory/accounts/{account}/root-key",
      { path: { account: toHex(account) } },
    );
    const change = served.ok ? toHex(fromBase64(served.data.changes[0] ?? "")) : "";
    expect(change).toContain(await deviceId(laptop));
    expect(await signIn(phrase)).toBe("replaced");
    expect(await signIn(next)).toBeInstanceOf(MemorySecretStore);

    // Each device reads what the change says of it, also the one it signed out.
    const of = async (device: SecretStore) => readReplacements(crypto, settings(device));
    const at = expect.any(Number);
    const [kept, ended] = [
      await of(await copyOf(tablet, new MemorySecretStore())),
      await of(laptop),
    ];
    expect(kept).toEqual({ ok: true, changes: 1, kept: [at], endedAt: null, recoveredAt: null });
    expect(ended).toEqual({ ok: true, changes: 1, kept: [], endedAt: at, recoveredAt: null });

    // The kept device learns of it, and from then on knows the new phrase.
    const elsewhere = { ok: false, step: "replaced_elsewhere" };
    expect(await prepareReplacement(crypto, settings(tablet))).toEqual(elsewhere);
    expect(await openRootKey(crypto, tablet, next)).toMatchObject({ ok: true });
  },
);

test("a replacement that cannot be right, or cannot be stored, sends nothing", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  const store = await copyOf(first, new FailingStore());
  let sent = 0;
  const counting = onChange(() => {
    sent++;
    return lost();
  });
  const keep = await listed(store, tablet);
  const other = crypto.generateRootKey().phrase();
  const right = {
    ...settings(store, counting),
    from: phrase,
    newPhrase: next,
    keep,
    keepOpeners: [],
  };
  for (const [wrong, expected] of [
    [{ from: "words" }, { step: "phrase", which: "old" }],
    [{ from: other }, { step: "other_root_key", which: "old" }],
    [{ newPhrase: phrase }, { step: "other_root_key", which: "new" }],
    [
      { keep: keep.map((device) => ({ ...device, recorded_at: device.recorded_at - 1 })) },
      { step: "list_mismatch" },
    ],
  ] as const) {
    expect(await replaceRootKey(crypto, { ...right, ...wrong })).toMatchObject(expected);
  }
  store.arm(1);
  await expect(replaceRootKey(crypto, right)).rejects.toThrow("full");
  expect(await readAccountRecord(store)).toMatchObject({ replacing: false });
  expect(sent).toBe(0);
});

test("after a refusal the same new phrase is signed again, and no other", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  // The tablet is blocked after its standing was read.
  const device = await deviceId(tablet);
  const before = await (await fetch(`${hub.url}/directory/key-standings/${device}`)).json();
  const rootKey = opened(phrase);
  const refused = onChange(async (url, init) => {
    const blocked = await blockDevice(crypto, { ...settings(first), rootKey, device });
    expect(blocked).toMatchObject({ ok: true });
    return fetch(url, init);
  });
  const keep = await listed(first, tablet);
  const options = { ...settings(first), from: phrase, newPhrase: next, keep, keepOpeners: [] };
  const answer = await replaceRootKey(crypto, { ...options, fetch: refused });
  if (answer.ok || answer.step !== "waiting") throw new Error("not refused");
  expect(answer.error instanceof ApiProblem && answer.error.is("revoked")).toBe(true);
  const newPhrase = crypto.generateRootKey().phrase();
  expect(await replaceRootKey(crypto, { ...options, newPhrase })).toMatchObject({ which: "new" });
  expect(await replaceRootKey(crypto, options)).toMatchObject({ step: "list_mismatch" });
  // What it learned holds against the answer from before the blocking.
  const replay: FetchFunction = async (url, init) =>
    url.endsWith(device) ? Response.json(before) : fetch(url, init);
  expect(await replaceRootKey(crypto, { ...options, fetch: replay })).toMatchObject({
    step: "list_mismatch",
  });
  expect(await replaceRootKey(crypto, { ...options, keep: [] })).toEqual(done);
  expect(await openRootKey(crypto, first, next)).toMatchObject({ ok: true });

  // The hub leaves out the change that this device verified, or adds one.
  for (const changes of [[], ["AAAA"], ["!"]]) {
    const other: FetchFunction = async (url, init) => {
      const response = await fetch(url, init);
      if (!url.endsWith("/root-key")) return response;
      return Response.json({ ...((await response.json()) as object), changes });
    };
    const prepared = await prepareReplacement(crypto, settings(first, other));
    expect(prepared).toMatchObject({ ok: false, step: "unverified" });
  }
});

test("a new phrase that opens another account is refused before anything is signed", async () => {
  const { first, phrase, next } = await threeDevices();
  const other = await threeDevices();
  const options = { ...settings(first), from: phrase, keep: [], keepOpeners: [] };
  expect(await replaceRootKey(crypto, { ...options, newPhrase: other.phrase })).toEqual({
    ok: false,
    step: "new_phrase_used",
  });
  expect(await readAccountRecord(first)).toMatchObject({ replacing: false });
  expect(await replaceRootKey(crypto, { ...options, newPhrase: next })).toEqual(done);
});

test("a reader who pinned the replaced root key verifies what a device with the new words signed", async () => {
  const { first, phrase, next } = await threeDevices();
  const publish = async (store: SecretStore, text: string) => {
    const session = await loadSession(crypto, store, hub.rootKey);
    if (session === null) throw new Error("signed out");
    const client = createApiClient({ ...settings(store), signer: session.signer() });
    const blocks = [{ kind: "text", text }] as const;
    const post = session.signPost({ blocks, language: "en" }, { createdAt: systemClock() });
    const path = { post_id: post.postIdText };
    expect(await client.put("/posts/{post_id}", { path, body: post.body })).toMatchObject({
      ok: true,
    });
    return { client, session, post };
  };
  const { post: old, session } = await publish(first, "Before the change.");
  const client = createApiClient(settings(first, caching()));
  const author = session.accountText;
  const pinned = async () => {
    const viewer = crypto.createViewerState(hub.rootKey);
    const read = await readPost({ client, viewer, postId: old.postIdText });
    expect(read).toMatchObject({ kind: "verified" });
    return viewer;
  };
  const readers = [await pinned(), await pinned(), await pinned()] as const;

  const options = { ...settings(first), from: phrase, newPhrase: next, keep: [], keepOpeners: [] };
  expect(await replaceRootKey(crypto, options)).toEqual(done);
  const joined = await signIn(next);
  if (typeof joined === "string") throw new Error(joined);
  const device = await publish(joined, "After the change.");
  const createdAt = systemClock();
  const story = device.session.signStory("After it too.", { language: "en", createdAt });
  expect(await publishStory({ client: device.client, story })).toEqual({ ok: true });
  const comment = device.session.signComment(old.postId, "And this.", { createdAt });
  expect(await sendComment({ client: device.client, comment })).toMatchObject({ ok: true });

  const postId = device.post.postIdText;
  const read = await readPost({ client, viewer: readers[0], postId });
  expect(read).toMatchObject({ kind: "verified" });
  const stories = await readAccountStories({ client, viewer: readers[1], account: author });
  expect(stories).toMatchObject({ failed: 0, stories: [{}] });
  // The reviewer publishes the comment in its own time.
  const page = async () => {
    const answer = await client.get("/comments/by-post/{post_id}", {
      path: { post_id: old.postIdText },
    });
    return answer.ok ? answer.data.comments.length : 0;
  };
  let tries = 0;
  while ((await page()) === 0) {
    tries += 1;
    if (tries > 100) throw new Error("the comment was not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const comments = await readPostComments({ client, viewer: readers[2], postId: old.postIdText });
  expect(comments).toMatchObject({ failed: 0, comments: [{}] });
});

/** Calls `then` once, after the answer to the first request to a URL with `part`. */
const after = (part: string, then: () => Promise<unknown>): FetchFunction => {
  let called = false;
  return async (url, init) => {
    const response = await fetch(url, init);
    if (called || !url.includes(part)) return response;
    called = true;
    await then();
    return response;
  };
};

test("two tabs that replace the phrase at once leave no change that cannot count", async () => {
  // This tab finished while the other one was about to store another change.
  const one = await threeDevices();
  const mine = {
    ...settings(one.first),
    from: one.phrase,
    newPhrase: one.next,
    keep: [],
    keepOpeners: [],
  };
  const finish = after("/key-standings/", async () => {
    expect(await replaceRootKey(crypto, mine)).toEqual(done);
  });
  const theirs = { ...mine, newPhrase: crypto.generateRootKey().phrase(), fetch: finish };
  await expect(replaceRootKey(crypto, theirs)).rejects.toThrow(AccountRecordChangedError);
  expect(await readAccountRecord(one.first)).toMatchObject({ replacing: false });
  expect(await openRootKey(crypto, one.first, one.next)).toMatchObject({ ok: true });

  // The other tab signed the same change earlier, and is about to store it.
  const two = await threeDevices();
  const again = {
    ...settings(two.first),
    from: two.phrase,
    newPhrase: two.next,
    keep: [],
    keepOpeners: [],
  };
  let behind = 0;
  const store = after("/key-standings/", async () => {
    const cut = await replaceRootKey(crypto, { ...again, fetch: onChange(lost) });
    expect(cut).toMatchObject({ step: "waiting" });
    behind = 86_710;
  });
  const clock = () => unixSeconds(systemClock() - behind);
  const earlier = replaceRootKey(crypto, { ...again, clock, fetch: store });
  await expect(earlier).rejects.toThrow(AccountRecordChangedError);
  expect(await resumeReplacement(crypto, settings(two.first))).toEqual(done);

  // This tab signs anew and finishes while the other one gives a change up.
  const three = await threeDevices();
  const shared = await copyOf(three.first, new SharedStore());
  const last = {
    ...settings(shared),
    from: three.phrase,
    keepOpeners: [],
    newPhrase: three.next,
    keep: [],
  };
  let late = 0;
  const turn = after("/key-standings/", async () => {
    late = 86_710;
  });
  const stored = {
    ...last,
    clock: () => unixSeconds(systemClock() - late),
    fetch: cutAtChange(turn),
  };
  expect(await replaceRootKey(crypto, stored)).toMatchObject({ step: "waiting" });
  shared.overtake = async () => expect(await replaceRootKey(crypto, last)).toEqual(done);
  const resumed = resumeReplacement(crypto, settings(shared, onChange(lost)));
  expect(await resumed).toEqual({ ...done, at: null });
});

test("a stored change ends when another one was first, or when it is too old", async () => {
  const { first, tablet, phrase, next } = await threeDevices();
  const twin = await copyOf(first, new MemorySecretStore());
  const keep = await listed(first, tablet);
  const options = { from: phrase, newPhrase: next, keep, keepOpeners: [] };

  // The clock is right until the last read before the change is signed.
  let behind = 0;
  const transport: FetchFunction = (url, init) => {
    if (url.endsWith(keep[0]?.key_id ?? "-")) behind = 86_710;
    return fetch(url, init);
  };
  const clock = () => unixSeconds(systemClock() - behind);
  const old = () => ({ ...settings(first, cutAtChange(transport)), clock, ...options });
  expect(await replaceRootKey(crypto, old())).toMatchObject({ step: "waiting" });
  expect(await readAccountRecord(first)).toMatchObject({ replacing: true });
  expect(await resumeReplacement(crypto, settings(first))).toMatchObject({
    ok: false,
    step: "expired",
  });
  expect(await readAccountRecord(first)).toMatchObject({ replacing: false });

  const cut = await replaceRootKey(crypto, { ...settings(first, onChange(lost)), ...options });
  expect(cut).toMatchObject({ step: "waiting" });
  // Signed again by a clock that went back, it still waits for the first one.
  behind = 0;
  expect(await replaceRootKey(crypto, old())).toMatchObject({ step: "waiting" });
  const offline = settings(first, onChange(lost));
  expect(await resumeReplacement(crypto, offline)).toMatchObject({ step: "waiting" });
  const newPhrase = crypto.generateRootKey().phrase();
  const won = await replaceRootKey(crypto, { ...settings(twin), ...options, newPhrase });
  expect(won).toEqual(done);
  const elsewhere = { ok: false, step: "replaced_elsewhere" };
  expect(await resumeReplacement(crypto, settings(first))).toEqual(elsewhere);
  expect(await readAccountRecord(first)).toMatchObject({ replacing: false });
  expect(await openRootKey(crypto, first, newPhrase)).toMatchObject({ ok: true });
});

test("the list is read page by page, and a new device learns from when it can", async () => {
  const { first, tablet } = await threeDevices();
  // The first page ends after one device. The hub answers the next one.
  const short: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    if (!url.endsWith("/keys")) return response;
    const [device] = ((await response.json()) as { devices: ListedDevice[] }).devices;
    return Response.json({ devices: [device], next_cursor: device?.key_id, changed_terms: [] });
  };
  const paged = await prepareReplacement(crypto, settings(first, short));
  const whole = await prepareReplacement(crypto, settings(first));
  expect(paged).toEqual(whole);
  if (!whole.ok) throw new Error(whole.step);
  expect(whole.devices).toHaveLength(3);
  const id = await deviceId(tablet);
  const until = whole.devices.find((device) => device.key_id === id)?.new_until;
  expect(until).toEqual(expect.any(Number));
  expect(await prepareReplacement(crypto, settings(tablet))).toEqual({
    ok: false,
    step: "too_new",
    until,
  });
});

test("a device blocks another, at once or once it is no longer new", async () => {
  const { first, tablet, laptop, phrase } = await threeDevices();
  const rootKey = opened(phrase);
  const block = async (from: SecretStore, to: SecretStore, fetch?: FetchFunction) =>
    blockDevice(crypto, { ...settings(from, fetch), rootKey, device: await deviceId(to) });
  const cut: FetchFunction = async (url, init) => {
    await fetch(url, init);
    return lost();
  };
  expect(await block(first, laptop, cut)).toMatchObject({ ok: false, step: "revocation" });
  expect(await acts(laptop)).toBe("wrong_signer");
  expect(await block(first, laptop)).toEqual({ ok: true, endedAt: expect.any(Number) });
  expect(await block(tablet, first)).toEqual({ ok: true, dueAt: expect.any(Number) });
  expect(await acts(first)).toBe("device_paused");
});

test("a change that cannot name every ended device names the first and the last", () => {
  const ended = ["a", "b", "c", "d", "e"];
  expect(listedAsEnded(ended, 5)).toEqual(ended);
  expect(listedAsEnded(ended, 3)).toEqual(["a", "d", "e"]);
  expect(listedAsEnded(ended, 0)).toEqual([]);
});

/** The root key of `phrase`, as `openRootKeyFrom` gives it. */
function opened(phrase: string) {
  const reading = crypto.readPhrase(phrase);
  if (!reading.ok) throw new Error(reading.fault.kind);
  return reading.rootKey;
}

async function clientOf(store: SecretStore, fetch?: FetchFunction) {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) throw new Error("signed out");
  return createApiClient({ ...settings(store, fetch), signer: session.signer() });
}

/** The conversations of the device of `store`, as a start of the app opens them. */
async function messagesOf(
  store: SecretStore,
  viewer = crypto.createViewerState(hub.rootKey),
  fetch?: FetchFunction,
) {
  const session = await loadSession(crypto, store, hub.rootKey);
  if (session === null) throw new Error("signed out");
  const client = await clientOf(store, fetch);
  const options = { crypto, client, session, viewer, store: new MemoryMessageStore() };
  return Messages.open({ ...options, ...(fetch && { fetch }) });
}

/** Two devices of an account, each with a backup of the message that somebody sent. */
async function backedUp() {
  const devices = await threeDevices();
  const { first, tablet, phrase } = devices;
  const root = crypto.readPhrase(phrase);
  if (!root.ok) throw new Error("no phrase");
  const { session, client } = await newAccount(crypto, hub);
  const store = new MemoryMessageStore();
  const viewer = crypto.createViewerState(hub.rootKey);
  const friend = await Messages.open({ crypto, client, session, viewer, store });
  const both = [await messagesOf(first), await messagesOf(tablet)] as const;
  for (const messages of both) expect(await messages.sync()).toBeNull();
  const account = toHex(
    (await loadSession(crypto, first, hub.rootKey))?.account ?? new Uint8Array(),
  );
  const started = await friend.start(account);
  if (!started.ok) throw new Error(String(started.error));
  await friend.send(started.id, "Hello.");
  expect(await friend.sync()).toBeNull();
  for (const messages of both) {
    expect(await messages.sync()).toBeNull();
    expect(await messages.backup.start(root.rootKey)).toBeNull();
    expect(await messages.backup.run()).toBeNull();
  }
  return { ...devices, both, chat: started.id };
}

/** A restore on a device that signs in with `phrase`. */
async function restoring(phrase: string, fetch?: FetchFunction, signal?: AbortSignal) {
  const store = await signIn(phrase);
  const root = crypto.readPhrase(phrase);
  if (typeof store === "string" || !root.ok) throw new Error("not signed in");
  const viewer = crypto.createViewerState(hub.rootKey);
  const messages = await messagesOf(store, viewer, fetch);
  const addresses = directoryAddresses(createApiClient(settings(store)), viewer);
  const access = { addresses, ...(signal && { signal }) };
  return { messages, got: await messages.backup.restore(root.rootKey, access) };
}

/** What a device that signs in with `phrase` gets from the backups. */
async function restored(phrase: string, chat: string, fetch?: FetchFunction) {
  const { messages, got } = await restoring(phrase, fetch);
  if (!got.ok) throw got.error;
  const lines = got.backups.some(({ result }) => result === "whole")
    ? await messages.lines(chat, 1, 9)
    : [];
  return [got.backups.map(({ result }) => result).sort(), lines.length];
}

test("the new phrase opens the backups, also that of a device that the change signs out", async () => {
  const { first, phrase, next, both, chat } = await backedUp();
  const options = { ...settings(first), from: phrase, newPhrase: next, keep: [], keepOpeners: [] };
  expect(await replaceRootKey(crypto, options)).toEqual(done);
  expect(await restored(next, chat)).toEqual([["whole", "whole"], 1]);
  // The device goes on with the new key, and nobody typed a phrase for it.
  expect(await both[0].backup.run({ now: true })).toBeNull();
  expect(await both[0].backup.start()).toBeNull();
});

test("after a stop in between the new phrase opens what is left, and seals it anew", async () => {
  const { first, tablet, phrase, next, both, chat } = await backedUp();
  const keep = await listed(first, tablet);
  const replacing = { from: phrase, newPhrase: next, keep, keepOpeners: [] };
  const cut = { ...settings(first, cutAtChange(fetch)), ...replacing };
  expect(await replaceRootKey(crypto, cut)).toMatchObject({ step: "waiting" });
  expect(await resumeReplacement(crypto, settings(first))).toMatchObject({
    ok: true,
    backups: { behind: 2 },
  });
  // Nothing new came, and still the tablet writes its backup again.
  expect(await both[1].backup.run({ now: true })).toBeNull();
  const list = await both[1].backup.list();
  const marks = list.ok && list.backups.map(({ own, behind }) => ({ own, behind }));
  expect(marks).toHaveLength(2);
  expect(marks).toContainEqual({ own: true, behind: false });
  expect(marks).toContainEqual({ own: false, behind: true });
  expect(await restored(next, chat)).toEqual([["whole", "whole"], 1]);
  const rootKey = opened(next);
  // A hub without what opens the older one.
  const kept: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    if (!url.endsWith("/identity/openers")) return response;
    return Response.json({ ...(await response.json()), earlier_backups: null });
  };
  expect(await resealBackups(crypto, { ...settings(first, kept), rootKey })).toEqual({
    ok: true,
    backups: { behind: 1, unverified: 0 },
  });
  expect(await resealBackups(crypto, { ...settings(first), rootKey })).toEqual({
    ok: true,
    backups: { behind: 0, unverified: 0 },
  });
  expect(await restored(next, chat)).toEqual([["whole", "whole"], 1]);
});

test("what opens the backups before goes from the hub once it says that none needs it", async () => {
  const { first, phrase, next } = await threeDevices();
  const kept = async () => {
    const read = await (await clientOf(first)).get("/identity/openers");
    if (!read.ok) throw read.error;
    return read.data.earlier_backups;
  };
  const none = { keep: [], keepOpeners: [] };
  // No answer is no list: a backup may still need it.
  const unread: FetchFunction = (url, init) =>
    new URL(url).pathname.endsWith("/media/backups") ? lost() : fetch(url, init);
  const change = { from: phrase, newPhrase: next, ...none };
  expect(await replaceRootKey(crypto, { ...settings(first, unread), ...change })).toMatchObject({
    ok: true,
    backups: null,
  });
  expect(await kept()).toEqual(expect.any(String));
  const last = { from: next, newPhrase: crypto.generateRootKey().phrase(), ...none };
  expect(await replaceRootKey(crypto, { ...settings(first), ...last })).toEqual(done);
  expect(await kept()).toBeNull();
});

describe("a change after one that left the backups behind", () => {
  async function leftBehind() {
    const { first, phrase, next, chat } = await backedUp();
    const none = { keep: [], keepOpeners: [] };
    const cut = { ...settings(first, cutAtChange(fetch)), from: phrase, newPhrase: next, ...none };
    expect(await replaceRootKey(crypto, cut)).toMatchObject({ step: "waiting" });
    expect(await resumeReplacement(crypto, settings(first))).toMatchObject({
      backups: { behind: 2 },
    });
    return {
      first,
      chat,
      change: { from: next, newPhrase: crypto.generateRootKey().phrase(), ...none },
    };
  }

  test("takes along the keys of both, and seals them all", async () => {
    const { first, chat, change } = await leftBehind();
    expect(await replaceRootKey(crypto, { ...settings(first), ...change })).toEqual(done);
    expect(await restored(change.newPhrase, chat)).toEqual([["whole", "whole"], 1]);
    // Nothing is sealed to an earlier key any more, so the hub keeps none.
    const read = await (await clientOf(first)).get("/identity/openers");
    expect(read.ok && read.data.earlier_backups).toBeNull();
  });

  test("says that they may be lost if the hub's copy does not open, and goes on if told to", async () => {
    const { first, change } = await leftBehind();
    const garbled: FetchFunction = async (url, init) => {
      const response = await fetch(url, init);
      if (!url.endsWith("/identity/openers")) return response;
      return Response.json({ ...(await response.json()), earlier_backups: "AAAA" });
    };
    const options = { ...settings(first, garbled), ...change };
    expect(await replaceRootKey(crypto, options)).toEqual({
      ok: false,
      step: "earlier_backups_closed",
    });
    expect(await replaceRootKey(crypto, { ...options, loseEarlierBackups: true })).toEqual({
      ...done,
      backups: { behind: 0, unverified: 2 },
    });
  });
});

test("a backup that lies under the name of another device is left as it is, and counted apart", async () => {
  const { first, tablet, phrase, next, chat } = await backedUp();
  const [phone, other] = [await clientOf(first), await clientOf(tablet)];
  const at = async (store: SecretStore) => ({ device_key_id: await deviceId(store) });
  const [own, theirs] = [await at(first), await at(tablet)];
  const index = await phone.get("/media/backups/{device_key_id}", { path: own });
  const before = await other.get("/media/backups/{device_key_id}", { path: theirs });
  if (!index.ok || !before.ok) throw new Error("no backups");
  // The hub cannot read whose it is.
  const body = { index: index.data.index, written_at: before.data.written_at };
  expect(await other.put("/media/backups/{device_key_id}", { path: theirs, body })).toMatchObject({
    ok: true,
  });
  const options = { ...settings(first), from: phrase, newPhrase: next, keep: [], keepOpeners: [] };
  const backups = { behind: 0, unverified: 1 };
  expect(await replaceRootKey(crypto, options)).toEqual({ ...done, backups });
  expect(await restored(next, chat)).toEqual([["unverified", "whole"], 1]);
  // It is still sealed to the earlier key, so the hub keeps that one.
  const read = await phone.get("/identity/openers");
  expect(read.ok && read.data.earlier_backups).not.toBeNull();
});

test("a hub that garbles backups and names another key for them is not believed", async () => {
  const { first, phrase, next, chat } = await backedUp();
  const own = await deviceId(first);
  const garbled: FetchFunction = async (url, init) => {
    const response = await fetch(url, init);
    const { pathname } = new URL(url);
    if ((init?.method ?? "GET") !== "GET" || !pathname.includes("/media/backups")) return response;
    const body = await response.json();
    const recipient = "0".repeat(64);
    if (pathname.endsWith("/backups")) {
      const backups = body.backups.map((one: object) => ({ ...one, recipient }));
      return Response.json({ backups });
    }
    // One is no base64 at all, and of the other the last byte is another one.
    if (pathname.endsWith(own)) return Response.json({ ...body, index: "?" });
    const index = fromBase64(body.index);
    index[index.length - 1] = (index.at(-1) ?? 0) ^ 1;
    return Response.json({ ...body, recipient, index: toBase64Url(index) });
  };
  expect(await restored(phrase, chat, garbled)).toEqual([["unverified", "unverified"], 0]);
  const change = { from: phrase, newPhrase: next, keep: [], keepOpeners: [] };
  expect(await replaceRootKey(crypto, { ...settings(first, garbled), ...change })).toEqual({
    ...done,
    backups: { behind: 0, unverified: 2 },
  });
});

test.each(["index", "part"])(
  "a restore that is stopped puts nothing on the device, and asks for nothing more: at the %s",
  async (where) => {
    const { phrase } = await backedUp();
    const stop = new AbortController();
    const later: string[] = [];
    let isRead = false;
    const stopping: FetchFunction = async (url, init) => {
      if (stop.signal.aborted) later.push(url);
      const response = await fetch(url, init);
      // The parts of a backup come after its index, from the storage.
      const isIndex = /\/media\/backups\/./.test(new URL(url).pathname);
      if (where === "index" ? isIndex : isRead) stop.abort();
      isRead ||= isIndex;
      return response;
    };
    const { messages, got } = await restoring(phrase, stopping, stop.signal);
    expect(got).toMatchObject({ ok: false, error: { kind: "network", aborted: true } });
    expect(messages.conversations).toEqual([]);
    expect(later).toEqual([]);
  },
);
