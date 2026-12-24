// The backup of a device's conversations against a fake hub, over rows as
// `Messages` writes them: what goes into it, and when it is not written.

import { createApiClient } from "@whitespace/api-client";
import {
  type ConversationState,
  fromBase64,
  loadCrypto,
  MemoryMessageStore,
  type MessageLine,
  Messages,
  type RootKey,
  type Session,
  toBase64Url,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { loadMessenger } from "../src/loadMessenger.ts";
import { mergeLines } from "../src/messageRestore.ts";
import { MESSAGE } from "../src/messageStore.ts";
import { loadFixture } from "./helpers.ts";
import { hubUrl, problem, type Request, World } from "./world.ts";

const f = loadFixture();
const HOUR = 3600;
const CHAT = "61".repeat(32);
const ANNA = "bd".repeat(16);

let crypto: WhitespaceCrypto;
let rootKey: RootKey;
beforeAll(async () => {
  crypto = await loadCrypto();
  const reading = crypto.readPhrase(f.accountPhrase);
  if (!reading.ok) throw new Error("no phrase");
  rootKey = reading.rootKey;
});

interface Brought {
  readonly index: string;
  readonly parts: readonly string[];
}

class Hub extends World {
  statement: string | null = null;
  rootKeyStatement = f.rootKeyStatement;
  readonly backups = new Map<string, Brought>();
  readonly #device: string;

  constructor(device: string) {
    super(f.now);
    this.#device = device;
  }

  override answer(request: Request): Response {
    const { method, url } = request;
    const text = new TextDecoder().decode(request.body ?? new Uint8Array());
    const at = `${method} ${url}`;
    const own = `/media/backups/${this.#device}`;
    if (at === "POST /media/attachments") {
      expect(JSON.parse(text)).not.toHaveProperty("group_id");
      return super.answer({ ...request, url: "/media/grants" });
    }
    if (at === "GET /directory/hub-keys") {
      return Response.json({ certificates: f.hubKeyCertificates.map(toBase64Url) });
    }
    if (at.endsWith("/root-key")) {
      return Response.json({ statement: toBase64Url(this.rootKeyStatement), changes: [] });
    }
    if (at === "GET /identity/backup-key") return Response.json({ statement: this.statement });
    if (at === "PUT /identity/backup-key") {
      this.statement = JSON.parse(text).statement;
      return new Response(null, { status: 204 });
    }
    if (at === "GET /media/backups") {
      const backups = [...this.backups.keys()].map((device_key_id) => ({ device_key_id }));
      return Response.json({ backups });
    }
    if (at === "PUT /media/backups") {
      const brought: Brought = JSON.parse(text);
      const missing = brought.parts.filter((part) => !this.objects.has(part));
      if (missing.length > 0) return problem(409, "objects_missing", { objects: missing });
      this.backups.set(this.#device, brought);
      return Response.json({ written_at: this.now });
    }
    if (at === `DELETE ${own}`) {
      this.backups.delete(this.#device);
      return new Response(null, { status: 204 });
    }
    return super.answer(request);
  }
}

const photo = {
  content_id: `01${"70".repeat(32)}`,
  key: "71".repeat(32),
  size: 5000,
  media_type: "image/png",
};
const said = (text: string, more: object = {}): MessageLine => ({
  kind: "message",
  id: "1d".repeat(16),
  account: ANNA,
  at: f.now,
  text,
  replyTo: null,
  evidence: null,
  state: "received",
  ...more,
});

class Phone {
  readonly session: Session = crypto.generateSession(f.account, f.hubRootKey);
  readonly store = new MemoryMessageStore();
  readonly device = Buffer.from(this.session.deviceKeyId).toString("hex");
  readonly hub = new Hub(this.device);
  lines: MessageLine[] = [];

  async tab(): Promise<Messages> {
    const { session, store, hub } = this;
    const { fetch } = hub;
    const clock = () => unixSeconds(hub.now);
    const viewer = crypto.createViewerState(f.hubRootKey, clock);
    viewer.pinOwnRootKey(f.account, f.accountRootKey);
    const client = createApiClient({
      baseUrl: hubUrl,
      fetch,
      signer: session.signer(clock),
    });
    return Messages.open({ crypto, client, fetch, session, viewer, store, clock });
  }

  /** Writes a chat with `lines` as the store holds one, and opens it. */
  async holds(
    lines: MessageLine[],
    more: { readonly state?: ConversationState; readonly waiting?: readonly number[] } = {},
  ): Promise<Messages> {
    this.lines = lines;
    await this.tab();
    const rows = new Map(await this.store.load(this.device));
    const head = rows.get("head") ?? null;
    for (const name of ["head", "index", "backup"]) rows.delete(name);
    const messenger = this.session.openMessenger(await loadMessenger(), rows, f.now);
    const put = (name: string, value: unknown) =>
      [name, messenger.seal(name, JSON.stringify(value))] as const;
    const chat = {
      ...{ id: CHAT, with: ANNA, group: null, state: "open", waiting: [], unread: false },
      ...{ lines: lines.length, at: f.now, ...more },
    };
    const index = { conversations: [chat], packages: 0, lastResort: 0, refused: 0 };
    const named = lines.map((line, i) => put(MESSAGE + messenger.hide(`0-${i + 1}`), line));
    const next = globalThis.crypto.getRandomValues(new Uint8Array(16));
    const changes = new Map([["head", next] as const, put("index", index), ...named]);
    expect(await this.store.write(this.device, head, changes)).toBe(true);
    return this.tab();
  }

  /** What the backup at the hub says, opened with the phrase, line by line in the order of the parts. */
  async backedUp(): Promise<{ place: number; text: string; state: string }[]> {
    const brought = this.hub.backups.get(this.device);
    if (brought === undefined) return [];
    const { deviceKey } = this.session;
    const sealed = fromBase64(brought.index);
    const payload = rootKey.openBackup(sealed, deviceKey, f.account, unixSeconds(this.hub.now));
    const messenger = this.session.openMessenger(await loadMessenger(), new Map(), f.now);
    const { parts } = JSON.parse(messenger.readIndex(payload));
    expect(parts.map((part: { content_id: string }) => part.content_id)).toEqual(brought.parts);
    return parts.flatMap((part: { content_id: string }) => {
      const bytes = this.hub.objects.get(part.content_id) ?? new Uint8Array();
      return JSON.parse(messenger.openLines(JSON.stringify(part), bytes));
    });
  }
}

const inShort = ({ place, state, text }: { place: number; state: string; text: string }) =>
  `${place} ${state}: ${text}`;

test("a backup holds what is final, and the next one the rest", async () => {
  const phone = new Phone();
  const lines = [
    said("one"),
    said("two", { state: "sent" }),
    said("three", { state: "waiting" }),
    said("four"),
    // Nobody can load this photo, so no other device could show it.
    said("five", { state: "refused", photo: { ...photo, locations: [] } }),
  ];
  const messages = await phone.holds(lines, { waiting: [3] });
  // Nobody asked for one.
  expect(await messages.backup.run()).toBeNull();
  expect(phone.hub.requests).toEqual([]);

  expect(await messages.backup.start(rootKey)).toBeNull();
  expect(await messages.backup.run()).toBeNull();
  expect((await phone.backedUp()).map(inShort)).toEqual(["1 received: one", "2 sent: two"]);
  expect(messages.backup.state).toMatchObject({ on: true, gone: false, writtenAt: f.now });

  lines[2] = said("three", { state: "refused" });
  const later = await phone.holds(lines);
  const sent = () => phone.hub.sent("PUT /media/backups").length;
  phone.hub.now += HOUR - 1;
  expect(await later.backup.run()).toBeNull();
  expect(sent()).toBe(1);
  // Before a sign-out nothing waits.
  expect(await later.backup.run({ now: true })).toBeNull();
  const texts = (await phone.backedUp()).map(inShort);
  expect(texts.slice(1)).toEqual(["2 sent: two", "3 refused: three", "4 received: four"]);
  // Nothing new.
  phone.hub.now += 2 * HOUR;
  expect(await later.backup.run({ now: true })).toBeNull();
  expect(sent()).toBe(2);
});

test("a message that waited when its conversation ended counts as late", async () => {
  const phone = new Phone();
  const waits = said("one", { state: "waiting" });
  const messages = await phone.holds([waits], { waiting: [1], state: "gone" });
  await messages.backup.start(rootKey);
  await messages.backup.run();
  expect((await phone.backedUp()).map(inShort)).toEqual(["1 late: one"]);
});

test("a full part is uploaded once, and all of them again after the hub lost one", async () => {
  const phone = new Phone();
  const long = (n: number) => said(`${n} ${"a".repeat(5000)}`);
  const lines = Array.from({ length: 450 }, (_, i) => long(i + 1));
  const messages = await phone.holds(lines);
  await messages.backup.start(rootKey);
  expect(await messages.backup.run()).toBeNull();
  const first = phone.hub.backups.get(phone.device)?.parts ?? [];
  expect(first.length).toBeGreaterThan(2);

  const all = [...lines, long(451)];
  const later = await phone.holds(all);
  expect(await later.backup.run({ now: true })).toBeNull();
  const second = phone.hub.backups.get(phone.device)?.parts ?? [];
  expect(second.slice(0, -1)).toEqual(first.slice(0, -1));
  expect(second.at(-1)).not.toBe(first.at(-1));
  const uploads = () => phone.hub.sent("POST provider:/v1/uploads").length;
  expect(uploads()).toBe(first.length + 1);

  phone.hub.objects.clear();
  const last = await phone.holds([...all, long(452)]);
  expect(await last.backup.run({ now: true })).toBeNull();
  // The last part in vain, then all of them.
  expect(uploads()).toBe(2 * first.length + 2);
  const places = (await phone.backedUp()).map(({ place }) => place);
  expect(places).toEqual(Array.from({ length: 452 }, (_, i) => i + 1));
});

test("each device keeps its order, and what comes from a backup goes first in a second", () => {
  const line = (text: string, at: number) => said(text, { id: text, at });
  // The clock of the hub went back between the two of each.
  const [own, saved] = [
    [line("c", 10), line("d", 5)],
    [line("a", 10), line("b", 7)],
  ];
  const texts = mergeLines([own, saved]).map((one) => one.kind === "message" && one.text);
  expect(texts).toEqual(["a", "b", "c", "d"]);
});

test("a device whose backup is gone writes none until the person asks again", async () => {
  const phone = new Phone();
  const messages = await phone.holds([said("one")]);
  await messages.backup.start(rootKey);
  await messages.backup.run();
  phone.hub.backups.clear();
  const later = await phone.holds([said("one"), said("two")]);
  expect(await later.backup.run({ now: true })).toBe("gone");
  expect(await later.backup.run({ now: true })).toBeNull();
  expect(phone.hub.backups.size).toBe(0);
  expect((await phone.tab()).backup.state).toMatchObject({ on: false, gone: true });

  // The hub has the key, so nobody types the phrase again.
  expect(await later.backup.start()).toBeNull();
  await later.backup.run({ now: true });
  expect(await phone.backedUp()).toHaveLength(2);
  expect(await later.backup.delete()).toBeNull();
  expect(phone.hub.backups.size).toBe(0);
  expect(later.backup.state).toMatchObject({ on: false, gone: false });
});

test("a device keeps the answer that the person wants no backup", async () => {
  const phone = new Phone();
  const messages = await phone.holds([said("one")]);
  expect(messages.backup.state.answered).toBe(false);
  await messages.backup.decline();
  expect((await phone.tab()).backup.state).toMatchObject({ on: false, answered: true });
  expect(phone.hub.requests).toEqual([]);
});

test("a try that failed counts until the next one, which a sign-out does not wait for", async () => {
  const phone = new Phone();
  const messages = await phone.holds([said("one")]);
  await messages.backup.start(rootKey);
  const down = { kind: "network" };
  phone.hub.once("PUT /media/backups", () => {
    throw new TypeError("offline");
  });
  expect(await messages.backup.run()).toMatchObject(down);
  // This one finds that it is too early while the other call comes.
  const [early, now] = [messages.backup.run(), messages.backup.run({ now: true })];
  expect(await early).toMatchObject(down);
  expect(await now).toBeNull();
  expect(await phone.backedUp()).toHaveLength(1);
  expect(await messages.backup.run()).toBeNull();
});

test("a backup that another tab turns off while it is written does not stay", async () => {
  const phone = new Phone();
  const messages = await phone.holds([said("one")]);
  await messages.backup.start(rootKey);
  const other = await phone.tab();
  phone.hub.once("PUT /media/backups", async (request) => {
    await other.backup.delete();
    return phone.hub.answer(request);
  });
  await messages.backup.run();
  expect(phone.hub.backups.size).toBe(0);
});

test("a device seals to no key but that of the current phrase", async () => {
  const phone = new Phone();
  const messages = await phone.holds([said("one")]);
  expect(await messages.backup.start()).toBe("needs_phrase");
  expect(messages.backup.state.on).toBe(false);

  // Somebody who has the phrase named a key of their own.
  const thief = crypto.generateRootKey();
  phone.hub.statement = thief.signBackupKey(f.account, 7, f.now).body.statement;
  expect(await messages.backup.start()).toBe("needs_phrase");
  await expect(messages.backup.start(thief)).rejects.toMatchObject({ code: "wrong_signer" });

  expect(await messages.backup.start(rootKey)).toBeNull();
  const { statement } = phone.hub;
  // The hub loses it, or hands out another one: this device brings it again.
  phone.hub.statement = null;
  await messages.backup.run();
  expect(phone.hub.statement).toBe(statement);
  expect(await phone.backedUp()).toHaveLength(1);
});
