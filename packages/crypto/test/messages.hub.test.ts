// Conversations against the real hub, through `Messages`. Runs with both
// bindings: `test:hub` takes the WebAssembly module, `test:native` the
// library of the phone app.

import { readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  directoryAddresses,
  loadCrypto,
  MemoryMessageStore,
  type MessageLine,
  type MessagePhoto,
  type MessageRef,
  type MessageStore,
  Messages,
  type PhotoResult,
  StaffClient,
  systemClock,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, clientOf, newAccount, withSecondDevice } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub, withHandlers } from "./hub.ts";
import { png } from "./png.ts";
import { problem } from "./world.ts";

const HOUR = 3600;
const DAY = 24 * HOUR;
let crypto: WhitespaceCrypto;
let hub: TestHub;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub(withHandlers);
});

afterAll(stopAllHubs);

function inShort(line: MessageLine): string {
  switch (line.kind) {
    case "message":
      return `${line.state}: ${line.text}`;
    case "name":
      return `name: ${line.name}`;
    case "hidden":
      return "hidden";
    case "devices":
      return `+${line.added.length} -${line.removed.length}`;
  }
}

/** A device that a test can start again over what it stored. */
class Device {
  readonly session: Account["session"];
  store: MessageStore = new MemoryMessageStore();
  fetch: FetchFunction | undefined;
  /** The way to the storage, for an upload. */
  storage: (input: string, init: RequestInit) => Promise<Response> = globalThis.fetch;
  readonly viewer: ViewerState;
  /** The addresses that a photo was asked for at. */
  readonly asked: string[] = [];
  /** How far the device's clock is ahead. */
  ahead = 0;
  readonly #hub: TestHub;
  #open: Messages | null = null;

  constructor({ session }: Account, on = hub) {
    this.session = session;
    this.#hub = on;
    this.viewer = crypto.createViewerState(on.rootKey);
  }

  tab(): Promise<Messages> {
    const { session, viewer, store } = this;
    const client = clientOf(this.#hub, session, this.fetch);
    const clock = () => unixSeconds(systemClock() + this.ahead);
    const upload = (input: string, init: RequestInit) => this.storage(input, init);
    return Messages.open({ crypto, client, fetch: upload, session, viewer, store, clock });
  }

  async messages(): Promise<Messages> {
    this.#open ??= await this.tab();
    return this.#open;
  }

  stop(): void {
    this.#open = null;
  }

  async sync(): Promise<void> {
    const error = await (await this.messages()).sync();
    if (error !== null) throw error;
  }

  async start(account: string): Promise<string> {
    const started = await (await this.messages()).start(account);
    if (!started.ok) throw new Error(String(started.error));
    return started.id;
  }

  async say(id: string, text: string, replyTo?: MessageLine): Promise<void> {
    let to: MessageRef | null = null;
    if (replyTo !== undefined) {
      if (replyTo.kind !== "message" || replyTo.id === null) throw new Error("no message");
      to = { id: replyTo.id, account: replyTo.account };
    }
    await (await this.messages()).send(id, text, to);
    await this.sync();
  }

  /** Reports `lines` that `account` sent. */
  async report(id: string, account: string, lines: readonly MessageLine[]) {
    const messages = (await this.messages()).reported(lines) ?? [];
    expect(messages).toHaveLength(lines.length);
    const body = {
      ...({
        account,
        group_id: id,
        messages,
        category: "harassment",
        ground: "guideline",
      } as const),
      explanation: "They follow me.",
    };
    return clientOf(this.#hub, this.session).post("/moderation/reports", { body });
  }

  async lines(id: string): Promise<MessageLine[]> {
    return (await this.messages()).lines(id, 1, 1000);
  }

  /** The photo of line `number`, with what of its reference `change` says. */
  async photo(id: string, number: number, change?: Partial<MessagePhoto>): Promise<PhotoResult> {
    const line = (await this.lines(id))[number - 1];
    if (line?.kind !== "message" || line.photo === undefined) throw new Error("no photo");
    const addresses = directoryAddresses(createApiClient({ baseUrl: this.#hub.url }), this.viewer);
    const fetch = (input: string, init: RequestInit) => {
      this.asked.push(input);
      return globalThis.fetch(input, init);
    };
    const options = { addresses, fetch };
    return (await this.messages()).openPhoto({ ...line.photo, ...change }, options);
  }

  /** The lines as `name: text`, or what the devices of the conversation did. */
  async shown(id: string): Promise<string[]> {
    return (await this.lines(id)).map(inShort);
  }
}

/** Runs `meanwhile` once, just before a write. */
class SharedStore extends MemoryMessageStore {
  meanwhile: (() => Promise<unknown>) | null = null;
  override async write(...change: Parameters<MessageStore["write"]>): Promise<boolean> {
    const run = this.meanwhile;
    this.meanwhile = null;
    await run?.();
    return super.write(...change);
  }
}

test("two accounts write to each other, and the second device of one reads along", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  for (const device of [phone, laptop]) await device.sync();

  const id = await alice.start(phone.session.accountText);
  await alice.say(id, "Hello.");
  for (const device of [phone, laptop]) await device.sync();
  const [question] = await phone.lines(id);
  // What a report needs lies beside the message.
  expect(question).toMatchObject({
    evidence: {
      device: Buffer.from(alice.session.deviceKeyId).toString("hex"),
      epoch: 1,
      tag: expect.stringMatching(/^[0-9a-f]{64}$/),
      opening_key: expect.stringMatching(/^[0-9a-f]{64}$/),
    },
  });
  await phone.say(id, "Hello, Alice.", question);
  for (const device of [alice, laptop]) await device.sync();

  expect(await alice.shown(id)).toEqual(["sent: Hello.", "received: Hello, Alice."]);
  expect(await phone.shown(id)).toEqual(["received: Hello.", "sent: Hello, Alice."]);
  const [hello, answer] = await laptop.lines(id);
  expect(hello).toMatchObject({ text: "Hello.", account: alice.session.accountText });
  expect(answer).toMatchObject({
    text: "Hello, Alice.",
    account: phone.session.accountText,
    replyTo: { account: alice.session.accountText },
  });
  const [conversation] = (await laptop.messages()).conversations;
  expect(conversation).toMatchObject({ id, with: alice.session.accountText, state: "open" });

  // An answer from the own account, also from another device, is nothing new.
  const isNew = async (device: Device) => (await device.messages()).conversations[0]?.unread;
  expect(await Promise.all([alice, phone, laptop].map(isNew))).toEqual([true, false, false]);
  await (await alice.messages()).seen(id, 1);
  expect(await isNew(alice)).toBe(true);
  await (await alice.messages()).seen(id, 2);
  expect(await isNew(alice)).toBe(false);
  // The store cannot tell from a name which conversation has a line.
  const device = Buffer.from(alice.session.deviceKeyId).toString("hex");
  expect(await alice.store.read(device, ["message-0-1"])).toEqual([null]);
  // The other account has the one conversation already.
  expect(await phone.start(alice.session.accountText)).toBe(id);

  // The hub finds its tag on what the device kept, also of an answer.
  await alice.say(id, "I know where you live.", (await alice.lines(id))[1]);
  await phone.sync();
  const [messages, lines] = [await phone.messages(), await phone.lines(id)];
  expect(messages.reported(lines)).toBeNull();
  const endless = lines.slice(0, 1).map((line) => ({ ...line, text: "a".repeat(100_000) }));
  expect(messages.reported(endless)).toBeNull();
  const theirs = lines.filter((_, place) => place !== 1);
  expect(await phone.report(id, alice.session.accountText, theirs)).toMatchObject({ ok: true });
});

test("a photo reaches every device of the conversation, and its storage holds it sealed", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  for (const device of [phone, laptop]) await device.sync();
  const id = await alice.start(phone.session.accountText);
  const [bytes, mediaType] = [png(40, 30, 7), "image/png"];
  const garden = { ok: true, bytes, mediaType };
  await (await alice.messages()).sendPhoto(id, { bytes, mediaType }, "The garden.");

  // It waits for a way to the storage, also through a restart, and holds up no text.
  alice.stop();
  alice.storage = async () => Promise.reject(new TypeError("no network"));
  const halts = await (await alice.messages()).uploadPhotos();
  alice.storage = globalThis.fetch;
  expect(halts).toEqual([{ id, line: 1, reason: "network" }]);
  await alice.say(id, "Did you get it?");
  expect(await alice.shown(id)).toEqual(["waiting: The garden.", "sent: Did you get it?"]);
  expect(await alice.photo(id, 1)).toEqual(garden);

  const started: number[] = [];
  const onStart = (_: string, line: number) => started.push(line);
  for (const _ of [1, 2]) {
    expect(await (await alice.messages()).uploadPhotos({ onStart })).toEqual([]);
    await alice.sync();
  }
  expect(started).toEqual([1]);
  expect(await alice.shown(id)).toContain("sent: The garden.");
  expect(await alice.photo(id, 1)).toEqual(garden);
  // The device keeps no copy of its own.
  expect(await alice.photo(id, 1, { locations: [] })).toMatchObject({ reason: "not_served" });
  for (const device of [phone, laptop]) {
    await device.sync();
    expect(await device.shown(id)).toEqual(["received: Did you get it?", "received: The garden."]);
    expect(await device.photo(id, 2)).toEqual(garden);
  }
  // The sender does not learn of it: the storage counts the load for no account.
  expect(phone.asked).toEqual([expect.stringMatching(/\?attribution=none$/)]);
  // What the device kept of the message proves the photo to the hub.
  const [line] = (await phone.lines(id)).slice(1);
  if (line === undefined) throw new Error("no message");
  const report = await phone.report(id, alice.session.accountText, [line]);
  expect(report).toMatchObject({ ok: true });
  const wrong = await phone.photo(id, 2, { key: "00".repeat(32) });
  expect(wrong).toEqual({ ok: false, reason: "damaged" });

  const folder = join(tmpdir(), `${hub.database}_storage`, "objects");
  const files = readdirSync(folder).map((name) => readFileSync(join(folder, name)));
  expect(files.map((file) => file.length)).toEqual([bytes.length + 40]);
  expect(files.some((file) => file.includes(Buffer.from(bytes.subarray(0, 8))))).toBe(false);
});

// `test:native` leaves it out by its name: the library of the phone has no staff key.
test("a moderator opens the photo of a reported message", async () => {
  const key = crypto.generateStaffKey();
  const env = { WS_STAFF_FIRST_OWNER_KEY: key.verifyingKeyText };
  const staffed = await startHub({ ...withHandlers, env });
  const { rootKey: hubRootKey, firstOwner, url: baseUrl } = staffed;
  const signer = key.staffSigner({ hubRootKey, staffId: firstOwner ?? "" });
  const moderator = new StaffClient({ baseUrl, signer, allowCleartextSigning: true });
  const alice = new Device(await newAccount(crypto, staffed), staffed);
  const bob = new Device(await newAccount(crypto, staffed), staffed);
  await bob.sync();
  const id = await alice.start(bob.session.accountText);
  const [bytes, mediaType] = [png(40, 30, 7), "image/png"];
  await (await alice.messages()).sendPhoto(id, { bytes, mediaType }, "The garden.");
  expect(await (await alice.messages()).uploadPhotos()).toEqual([]);
  await alice.sync();
  await bob.sync();
  const [line] = await bob.lines(id);
  if (line?.kind !== "message" || line.id === null) throw new Error("no message");
  await bob.report(id, alice.session.accountText, [line]);

  const cases = await moderator.cases();
  const caseId = (cases.ok && cases.data.cases[0]?.case_id) || "";
  expect(await moderator.caseMessages(caseId)).toMatchObject({
    data: { messages: [{ text: "The garden.", photo: mediaType }] },
  });
  const opened = await moderator.caseMessagePhoto(caseId, line.id);
  expect(new Uint8Array(await opened.arrayBuffer())).toEqual(bytes);
});

test("a photo that nobody gets is not kept", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const bob = await newAccount(crypto, hub);
  await new Device(bob).sync();
  const ended: string[] = [];
  alice.fetch = (input, init) => {
    const [, attachment] = String(input).split("/media/attachments/");
    if (init.method === "DELETE" && attachment !== undefined) ended.push(attachment);
    return globalThis.fetch(input, init);
  };
  const id = await alice.start(bob.session.accountText);
  const messages = await alice.messages();
  const send = (seed: number) =>
    messages.sendPhoto(id, { bytes: png(4, 4, seed), mediaType: "image/png" });

  await send(1);
  alice.storage = async () => problem(403, "delisted");
  const halts = await messages.uploadPhotos();
  alice.storage = globalThis.fetch;
  expect(halts).toEqual([{ id, line: 1, reason: "delisted" }]);

  // A block comes between the upload and the message.
  await send(2);
  expect(await messages.uploadPhotos()).toEqual([]);
  const path = { account: alice.session.accountText };
  expect((await bob.client.put("/social/blocks/{account}", { path })).ok).toBe(true);
  await alice.sync();
  const refused = (await alice.lines(id))[1];
  const photo = refused?.kind === "message" ? refused.photo : undefined;
  expect(ended).toEqual([photo?.content_id]);

  await send(3);
  await messages.end(id);
  await alice.sync();
  expect(await messages.uploadPhotos()).toEqual([]);
  expect(await alice.shown(id)).toEqual(["refused: ", "refused: ", "late: "]);
  for (const line of [1, 3]) {
    expect(await alice.photo(id, line)).toMatchObject({ reason: "not_served" });
  }
});

test("an answer to a story names the story to the author, and to nobody else", async () => {
  const [author, reader] = [
    new Device(await newAccount(crypto, hub)),
    new Device(await newAccount(crypto, hub)),
  ];
  const story = `01${"5e".repeat(32)}`;
  const requests: string[] = [];
  reader.fetch = (input, init) => {
    const body = init?.body;
    const text = body instanceof Uint8Array ? new TextDecoder().decode(body) : String(body);
    requests.push(`${String(input)} ${text}`);
    return globalThis.fetch(input, init);
  };
  await author.sync();
  const id = await reader.start(author.session.accountText);
  await (await reader.messages()).send(id, "Where was that?", { story });
  await reader.sync();
  await author.sync();
  const answer = { text: "Where was that?", replyTo: { story } };
  expect(await author.lines(id)).toMatchObject([{ ...answer, state: "received" }]);
  expect(await reader.lines(id)).toMatchObject([{ ...answer, state: "sent" }]);
  // The hub gets it in no request, in any of the forms it writes ids in.
  const bytes = Buffer.from(story, "hex");
  const forms = [story, bytes.toString("base64url"), bytes.toString("base64")];
  const sent = requests.join("\n");
  expect(sent).toContain(`/messaging/groups/${id}/messages {"message":`);
  expect(forms.filter((form) => sent.includes(form))).toEqual([]);
});

test("no lost request, lost answer or stop at a write loses or doubles a message", async () => {
  const [alice, bob] = [
    new Device(await newAccount(crypto, hub)),
    new Device(await newAccount(crypto, hub)),
  ];
  let losses = 0;
  for (const device of [alice, bob]) {
    // Every kind of request that changes the hub is lost once before it and once after it.
    const lost = new Map<string, number>();
    device.fetch = async (input, init) => {
      const kind = `${init?.method} ${String(input).replace(/[0-9a-f]{64}|\d+$/, "")}`;
      const count = init?.method === "GET" ? 2 : (lost.get(kind) ?? 0);
      lost.set(kind, count + 1);
      if (count < 2) losses++;
      if (count === 0) throw new TypeError("lost on its way to the hub");
      const response = await globalThis.fetch(input, init);
      if (count === 1) throw new TypeError("lost on its way back");
      return response;
    };
  }
  let stops = 0;
  class StoppingStore extends MemoryMessageStore {
    #writes = 0;
    #next = 1;
    /** Stops at more and more distant writes, by turns before and after the write. */
    override async write(...change: Parameters<MessageStore["write"]>): Promise<boolean> {
      const stop = ++this.#writes === this.#next;
      if (stop) this.#next += ++stops;
      if (stop && stops % 2 === 1) throw new Error("stopped before a write");
      const done = await super.write(...change);
      if (stop) throw new Error("stopped after a write");
      return done;
    }
  }
  /** Runs `step` on a device that starts again after each failure. */
  const through = async <T>(device: Device, step: (messages: Messages) => Promise<T | null>) => {
    for (let tries = 0; tries < 60; tries++) {
      const done = await device
        .messages()
        .then(step)
        .catch(() => null);
      if (done !== null) return done;
      device.stop();
    }
    throw new Error("it never got through");
  };
  const sync = (device: Device) =>
    through(device, async (messages) => ((await messages.sync()) === null ? true : null));

  for (const device of [alice, bob]) device.store = new StoppingStore();
  await sync(bob);
  const id = await through(alice, async (messages) => {
    const started = await messages.start(bob.session.accountText);
    return started.ok ? started.id : null;
  });
  await sync(bob);
  for (const text of ["one", "two", "three"]) {
    for (const device of [alice, bob]) {
      const store = device.store;
      await through(device, async (messages) => {
        const before = messages.conversations[0]?.lines ?? 0;
        const said = messages.conversations.length > 0 && (await device.shown(id)).at(-1);
        if (said === `waiting: ${text}`) return true;
        await messages.send(id, text);
        return before >= 0;
      });
      expect(device.store).toBe(store);
      await sync(device);
    }
  }
  for (const device of [alice, bob, alice]) await sync(device);

  for (const device of [alice, bob]) {
    const lines = await device.lines(id);
    for (const own of [true, false]) {
      const said = lines.flatMap((line) =>
        line.kind === "message" && (line.account === device.session.accountText) === own
          ? [`${line.state}: ${line.text}`]
          : [],
      );
      const state = own ? "sent" : "received";
      expect(said).toEqual(["one", "two", "three"].map((text) => `${state}: ${text}`));
    }
  }
  expect((await alice.messages()).conversations).toHaveLength(1);
  // Five kinds of request, but Bob creates no group, each lost twice.
  expect(losses).toBeGreaterThanOrEqual(14);
  expect(stops).toBeGreaterThan(10);
});

test("a device that comes later is added, and one that is signed out is removed", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  await phone.sync();
  // The hub's answer does not name the laptop, which has no key packages yet.
  const id = await alice.start(phone.session.accountText);
  await alice.say(id, "Only for the phone.");
  await laptop.sync();
  await alice.sync();
  expect(await alice.shown(id)).toEqual(["sent: Only for the phone."]);

  alice.ahead = DAY;
  await alice.say(id, "For both.");
  for (const device of [alice, phone, laptop]) await device.sync();
  expect(await laptop.shown(id)).toEqual(["received: For both."]);
  expect(await phone.shown(id)).toEqual([
    "received: Only for the phone.",
    "+1 -0",
    "received: For both.",
  ]);

  const { accountText, deviceKeyId } = laptop.session;
  const signOut = laptop.session.signOut(systemClock());
  const ended = await first.client.post("/identity/accounts/{account}/sign-outs", {
    path: { account: accountText },
    body: signOut.body,
  });
  expect(ended.ok).toBe(true);
  // The hub tells the devices as soon as its handler ran.
  let shown: string[] = [];
  while (!shown.includes("+0 -1")) {
    await alice.sync();
    shown = await alice.shown(id);
  }
  const removed = (await alice.lines(id)).at(-1);
  const device = Buffer.from(deviceKeyId).toString("hex");
  expect(removed).toMatchObject({ kind: "devices", removed: [{ account: accountText, device }] });
  await alice.say(id, "Only for the phone again.");
  await phone.sync();
  expect((await phone.shown(id)).slice(-2)).toEqual([
    "+0 -1",
    "received: Only for the phone again.",
  ]);
});

test("two tabs over one store lose and double nothing when one writes between the other's steps", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const bob = new Device(await newAccount(crypto, hub));
  const store = new SharedStore();
  alice.store = store;
  await bob.sync();
  const id = await alice.start(bob.session.accountText);
  const [one, two] = [await alice.messages(), await alice.tab()];

  store.meanwhile = () => two.send(id, "from tab two");
  await one.send(id, "from tab one");
  expect(store.meanwhile).toBeNull();
  store.meanwhile = () => two.sync();
  expect(await one.sync()).toBeNull();
  await bob.sync();
  expect(await bob.shown(id)).toEqual(["received: from tab two", "received: from tab one"]);

  await bob.say(id, "to both");
  store.meanwhile = () => two.sync();
  expect(await one.sync()).toBeNull();
  expect(await one.lines(id, 1, 10)).toEqual(await two.lines(id, 1, 10));
  expect(await alice.shown(id)).toEqual([
    "sent: from tab two",
    "sent: from tab one",
    "received: to both",
  ]);
});

test("a tab that lost a race refuses no open conversation, and one refusal does not stop the rest", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const others = [
    new Device(await newAccount(crypto, hub)),
    new Device(await newAccount(crypto, hub)),
  ];
  const store = new SharedStore();
  alice.store = store;
  let refuse: (url: string) => Response | null = () => null;
  alice.fetch = async (input, init) => refuse(String(input)) ?? globalThis.fetch(input, init);
  const one = await alice.messages();
  refuse = (url) => {
    if (url.endsWith("/groups")) throw new TypeError("lost on its way to the hub");
    return null;
  };
  for (const other of others) {
    await other.sync();
    expect(await one.start(other.session.accountText)).toMatchObject({ ok: false });
  }
  // While this tab takes a refusal in, the other one opens both.
  refuse = (url) => {
    if (!url.endsWith("/groups")) return null;
    refuse = () => null;
    return problem(403, "not_reachable");
  };
  const two = await alice.tab();
  store.meanwhile = () => two.sync();
  expect(await one.sync()).toBeNull();
  expect(one.conversations.map(({ state }) => state)).toEqual(["open", "open"]);

  const ids = one.conversations.map(({ id }) => id);
  for (const id of ids) await one.send(id, "Hello.");
  refuse = (url) => (url.endsWith(`${ids[0]}/messages`) ? problem(422, "invalid_message") : null);
  expect(await one.sync()).toMatchObject({ status: 422 });
  expect(await Promise.all(ids.map((id) => alice.shown(id)))).toEqual([
    ["waiting: Hello."],
    ["sent: Hello."],
  ]);
});

test("the devices of another account are not taken for those of the one asked for", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const [bob, mallory] = [await newAccount(crypto, hub), await newAccount(crypto, hub)];
  const [asked, answered] = [bob.session.accountText, mallory.session.accountText];
  let lies = false;
  alice.fetch = (input, init) =>
    lies && String(input).endsWith("/key-standings")
      ? globalThis.fetch(String(input).replace(asked, answered), init)
      : globalThis.fetch(input, init);
  for (const account of [bob, mallory]) await new Device(account).sync();
  // Now this device can verify that these keys are those of the other account.
  await alice.start(answered);
  lies = true;
  await expect(alice.start(asked)).rejects.toMatchObject({ code: "wrong_account" });
  expect((await alice.messages()).conversations).toHaveLength(1);
});

test("a start that nobody can answer says so, and one that fell behind makes way for a new one", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const bob = new Device(await newAccount(crypto, hub));
  const { accountText } = bob.session;
  // The hub takes no key packages of Bob, who tries again after a day.
  let tries = 0;
  bob.fetch = async (input, init) => {
    if (init?.method !== "POST") return globalThis.fetch(input, init);
    tries++;
    return problem(409, "too_many_devices");
  };
  for (const hours of [24, 22]) {
    bob.ahead = -hours * 3600;
    await bob.sync();
  }
  expect(tries).toBe(1);
  // The hub answers that as it answers a block.
  const messages = await alice.messages();
  expect(await messages.start(accountText)).toEqual({ ok: false, error: "not_reachable" });
  expect(messages.conversations).toEqual([]);

  bob.ahead = 0;
  bob.fetch = undefined;
  bob.stop();
  await bob.sync();
  const id = await alice.start(accountText);
  await bob.sync();
  // The hub drops entries after 30 days: this stands in for its word.
  bob.fetch = async (input, init) => {
    const answer = await globalThis.fetch(input, init);
    if (init?.method !== "GET" || !String(input).endsWith("/queue")) return answer;
    return Response.json({ ...(await answer.json()), fell_behind: [id] });
  };
  bob.stop();
  await (await bob.messages()).send(id, "Still there?");
  await bob.sync();
  expect((await bob.messages()).conversations).toMatchObject([{ state: "behind" }]);
  expect(await bob.shown(id)).toEqual(["late: Still there?"]);
  const next = await bob.start(alice.session.accountText);
  await bob.say(next, "Here again.");
  await alice.sync();
  expect(await alice.shown(next)).toEqual(["received: Here again."]);
  expect(await alice.start(accountText)).toBe(next);
});

test("a block that comes before a join stops the messages, and an unblock brings all devices back", async () => {
  // Alice has a second device that never opened its messages.
  const alice = new Device((await withSecondDevice(crypto, hub)).first);
  const own = alice.session.accountText;
  let asked: string[] = [];
  alice.fetch = (input, init) => {
    const account = /\/key-packages\/([0-9a-f]{32})/.exec(String(input))?.[1];
    if (account !== undefined) asked.push(account === own ? "own" : "other");
    return globalThis.fetch(input, init);
  };
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  await phone.sync();
  const id = await alice.start(phone.session.accountText);
  await alice.say(id, "Hello.");
  // The laptop has none yet. The hub counts what it hands out of the phone.
  asked = [];
  for (const ahead of [DAY, DAY + HOUR]) {
    alice.ahead = ahead;
    await alice.sync();
  }
  expect(asked).toEqual(["other", "own"]);
  const path = { account: own };
  expect((await first.client.put("/social/blocks/{account}", { path })).ok).toBe(true);
  await phone.sync();
  await alice.say(id, "Are you there?");
  await phone.say(id, "No.");
  expect(await phone.shown(id)).toEqual(["received: Hello.", "refused: No."]);

  // Alice looks for the laptop again during the block, and gets nothing for it.
  // She waits longer each time, and takes no more packages of her own device.
  await laptop.sync();
  asked = [];
  const answers = [];
  for (let hour = 0; hour < 8; hour++) {
    alice.ahead = 2 * DAY + hour * HOUR;
    await alice.sync();
    answers.push(asked.splice(0).join(" "));
  }
  expect(answers).toEqual(["other own", "other", "", "other", "", "", "", "other"]);
  expect((await first.client.delete("/social/blocks/{account}", { path })).ok).toBe(true);
  alice.ahead = 2 * DAY + 15 * HOUR;
  await alice.say(id, "Back again.");
  for (const device of [phone, laptop]) await device.sync();
  expect(await alice.shown(id)).toEqual([
    "sent: Hello.",
    "refused: Are you there?",
    "sent: Back again.",
    "+1 -0",
  ]);
  expect(await laptop.shown(id)).toEqual(["received: Back again."]);
  expect((await phone.shown(id)).at(-1)).toBe("received: Back again.");
});

test("a conversation ends for both accounts, also when a commit comes before the leave", async () => {
  const alice = new Device(await newAccount(crypto, hub));
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  // Alice looks while the phone's first request to leave is on its way.
  let leaves = 0;
  phone.fetch = async (input, init) => {
    if (String(input).endsWith("/leave") && ++leaves === 1) await alice.sync();
    return globalThis.fetch(input, init);
  };
  await phone.sync();
  const id = await alice.start(phone.session.accountText);
  await alice.say(id, "Hello.");
  await phone.sync();
  await laptop.sync();

  // The next look of Alice adds the laptop.
  alice.ahead = DAY;
  await (await phone.messages()).end(id);
  await (await alice.messages()).send(id, "Are you there?");
  await phone.sync();
  expect(leaves).toBe(2);
  for (const device of [laptop, alice, phone]) await device.sync();

  const state = async (device: Device) => (await device.messages()).conversations[0]?.state;
  expect(await Promise.all([alice, phone, laptop].map(state))).toEqual(["gone", "left", "left"]);
  // What came with the commit was written before the end.
  expect(await phone.shown(id)).toEqual(["received: Hello.", "received: Are you there?"]);
  expect(await (await phone.messages()).send(id, "One more thing.")).toBeNull();

  const next = await phone.start(alice.session.accountText);
  expect(next).not.toBe(id);
  await phone.say(next, "Again.");
  await alice.sync();
  expect(await alice.shown(next)).toEqual(["received: Again."]);
});

/** `count` people on a device each, whom others can reach. */
async function people(count: number): Promise<Device[]> {
  const all: Device[] = [];
  for (let n = 0; n < count; n++) {
    const device = new Device(await newAccount(crypto, hub));
    await device.sync();
    all.push(device);
  }
  return all;
}

async function startGroup(founder: Device, others: Device[], name: string | null) {
  const accounts = others.map((other) => other.session.accountText);
  const started = await (await founder.messages()).startGroup(accounts, name);
  if (!started.ok) throw new Error(String(started.error));
  return started.id;
}

test("a group hears its founder's name for it, takes somebody in and lets others go", async () => {
  const [alice, bob, carol, dave] = (await people(4)) as [Device, Device, Device, Device];
  const [a, b, c, d] = [alice, bob, carol, dave].map((one) => one.session.accountText);
  const members = async (device: Device) => [...(await device.messages()).members(id)].sort();
  const id = await startGroup(alice, [bob, carol], "Choir");
  await alice.say(id, "Hello.");
  for (const device of [bob, carol]) await device.sync();
  await bob.say(id, "Hello from Bob.");
  await carol.sync();
  expect((await carol.messages()).conversations).toMatchObject([
    { id, with: null, group: { founder: a, name: "Choir" }, state: "open", unread: true },
  ]);
  expect(await carol.shown(id)).toEqual([
    "name: Choir",
    "received: Hello.",
    "received: Hello from Bob.",
  ]);
  expect((await carol.lines(id)).at(-1)).toMatchObject({ account: b });
  expect(await members(carol)).toEqual([a, b].sort());

  // Who comes reads from then on, and learns the name.
  const founder = await alice.messages();
  expect(await founder.invite(id, [d ?? ""])).toEqual({ ok: true, id, waiting: false });
  await alice.say(id, "Welcome, Dave.");
  for (const device of [bob, carol, dave]) await device.sync();
  expect(await dave.shown(id)).toEqual(["name: Choir", "received: Welcome, Dave."]);
  const came = (await bob.lines(id)).find((line) => line.kind === "devices");
  expect(came).toMatchObject({ came: [d], went: [] });

  // Who is taken out reads no more. Who leaves stays away.
  expect(await founder.expel(id, c ?? "")).toEqual({ ok: true, id, waiting: false });
  await (await bob.messages()).end(id);
  await bob.sync();
  await founder.rename(id, "Quartet");
  await alice.say(id, "Only for Dave.");
  for (const device of [carol, bob, dave]) await device.sync();
  const state = async (device: Device) => (await device.messages()).conversations[0]?.state;
  expect(await Promise.all([carol, bob, dave].map(state))).toEqual(["ended", "left", "open"]);
  expect((await carol.shown(id)).at(-1)).toBe("received: Welcome, Dave.");
  expect((await dave.shown(id)).slice(-2)).toEqual(["name: Quartet", "received: Only for Dave."]);
  expect(await members(dave)).toEqual([a]);
  const refused = { ok: false, error: "account_left", accounts: [] };
  expect(await founder.invite(id, [b ?? ""])).toEqual(refused);

  // The founder leaves, and nobody is left to read.
  await founder.end(id);
  for (const device of [alice, dave]) await device.sync();
  expect(await Promise.all([alice, dave].map(state))).toEqual(["left", "gone"]);
});

test("a change of a group is made again when another commit comes first, and names whom nobody reaches", async () => {
  const [alice, carol, dave] = (await people(3)) as [Device, Device, Device];
  const { first, second } = await withSecondDevice(crypto, hub);
  const [phone, laptop] = [new Device(first), new Device(second)];
  await phone.sync();
  const id = await startGroup(alice, [phone, carol], null);
  for (const device of [phone, carol, laptop]) await device.sync();

  // The phone brings the laptop in just before the founder's commit.
  let commits = 0;
  alice.fetch = async (input, init) => {
    if (String(input).endsWith("/commits") && ++commits === 1) {
      phone.ahead = DAY;
      await phone.sync();
    }
    return globalThis.fetch(input, init);
  };
  alice.stop();
  const founder = await alice.messages();
  const { accountText } = dave.session;
  expect(await founder.invite(id, [accountText])).toEqual({ ok: true, id, waiting: false });
  expect(commits).toBe(2);
  await alice.say(id, "Hello.");
  for (const device of [laptop, dave]) {
    await device.sync();
    expect((await device.shown(id)).at(-1)).toBe("received: Hello.");
  }

  const away = (await newAccount(crypto, hub)).session.accountText;
  const refused = { ok: false, error: "not_reachable", accounts: [away] };
  expect(await founder.invite(id, [away])).toEqual(refused);
  expect(await founder.startGroup([accountText, away], null)).toEqual(refused);
});

test("an account reads nothing in a group from one that it blocks, and leaves one it is brought into", async () => {
  const [alice, bob, carol, dave] = (await people(4)) as [Device, Device, Device, Device];
  const path = { account: carol.session.accountText };
  const block = async (device: Device, { session } = carol) => {
    const path = { account: session.accountText };
    const done = await clientOf(hub, device.session).put("/social/blocks/{account}", { path });
    expect(done.ok).toBe(true);
  };
  const id = await startGroup(alice, [bob, carol, dave], null);
  for (const device of [bob, carol, dave]) await device.sync();
  await block(bob);
  for (const text of ["One.", "Two."]) await carol.say(id, text);
  await alice.say(id, "Hello.");
  await carol.say(id, "Three.");
  await bob.sync();
  await (await bob.messages()).seen(id, 3);
  const free = await clientOf(hub, bob.session).delete("/social/blocks/{account}", { path });
  expect(free.ok).toBe(true);
  await carol.say(id, "Four.");
  await bob.sync();
  const shown = ["hidden", "received: Hello.", "hidden", "received: Four."];
  expect(await bob.shown(id)).toEqual(shown);

  // The name that a blocked founder gives is text like any other.
  await block(bob, alice);
  const founder = await alice.messages();
  await founder.rename(id, "Read this, Bob");
  await alice.sync();
  await bob.sync();
  expect(await bob.shown(id)).toEqual([...shown, "hidden"]);
  expect((await bob.messages()).conversations).toMatchObject([{ group: { name: null } }]);

  // Dave keeps what is from before, and nothing of the group that he leaves at once.
  const { accountText } = dave.session;
  await dave.sync();
  const before = await dave.shown(id);
  expect(await founder.expel(id, accountText)).toEqual({ ok: true, id, waiting: false });
  await dave.sync();
  expect(await founder.invite(id, [accountText])).toEqual({ ok: true, id, waiting: false });
  await alice.say(id, "Welcome, Dave.");
  await block(dave);
  await dave.sync();
  expect((await dave.messages()).conversations).toMatchObject([{ state: "left" }]);
  expect(await dave.shown(id)).toEqual(before);
  await alice.sync();
  expect(founder.members(id)).not.toContain(accountText);
});

test("what somebody wrote before they were out of a group goes to nobody after they are back", async () => {
  const [alice, bob, carol, dave] = (await people(4)) as [Device, Device, Device, Device];
  const id = await startGroup(alice, [bob, carol], null);
  await bob.sync();
  const founder = await alice.messages();
  const { accountText } = bob.session;
  await founder.expel(id, accountText);
  await (await bob.messages()).send(id, "Only for Alice and Carol.");
  await bob.sync();
  expect(await bob.shown(id)).toEqual(["late: Only for Alice and Carol."]);

  await founder.invite(id, [dave.session.accountText]);
  await founder.invite(id, [accountText]);
  await bob.sync();
  await bob.say(id, "Hello.");
  await dave.sync();
  expect(await bob.shown(id)).toEqual(["late: Only for Alice and Carol.", "sent: Hello."]);
  expect(await dave.shown(id)).toEqual(["+1 -0", "received: Hello."]);
});

test("a change that the hub did not confirm waits, and the last member can be taken out", async () => {
  const [alice, bob, carol, dave] = (await people(4)) as [Device, Device, Device, Device];
  let commits: (() => Response)[] = [];
  alice.fetch = async (input, init) => {
    const answer = String(input).endsWith("/commits") ? commits.shift() : undefined;
    return answer?.() ?? globalThis.fetch(input, init);
  };
  alice.stop();
  const id = await startGroup(alice, [bob, carol], null);
  const founder = await alice.messages();
  const later = { ok: true, id, waiting: true };
  const lost = () => {
    throw new TypeError("lost on its way to the hub");
  };
  commits = [() => problem(429, "rate_limited"), lost, lost];
  expect(await founder.invite(id, [dave.session.accountText])).toEqual(later);
  // No other change goes out before the one that waits.
  expect(await founder.expel(id, carol.session.accountText)).toMatchObject({
    ok: false,
    error: { kind: "network" },
  });
  expect(founder.members(id)).toHaveLength(2);
  commits = [];
  await alice.sync();
  expect(founder.members(id)).toHaveLength(3);

  for (const { session } of [bob, carol, dave]) {
    const out = await founder.expel(id, session.accountText);
    expect(out).toEqual({ ok: true, id, waiting: false });
  }
  expect(founder.conversations).toMatchObject([{ state: "gone" }]);
  // Nobody hears a name any more.
  expect(await founder.rename(id, "Alone")).toBe(false);
  // Two people write to each other in a direct chat.
  const { accountText } = bob.session;
  await expect(founder.startGroup([accountText, accountText], null)).rejects.toMatchObject({
    code: "invalid_input",
  });
});

test("a group that did not reach the hub is started once", async () => {
  const [alice, bob, carol] = (await people(3)) as [Device, Device, Device];
  let lost = false;
  alice.fetch = async (input, init) => {
    if (String(input).endsWith("/messaging/groups") && !lost) {
      lost = true;
      throw new TypeError("lost on its way to the hub");
    }
    return globalThis.fetch(input, init);
  };
  alice.stop();
  const id = await startGroup(alice, [bob, carol], "Choir");
  expect((await alice.messages()).conversations).toMatchObject([{ id, state: "new" }]);
  await alice.say(id, "Hello.");
  await bob.sync();
  expect(await bob.shown(id)).toEqual(["name: Choir", "received: Hello."]);
});

test("a name that somebody else than the founder gives a group counts for nobody", async () => {
  const [alice, bob, carol] = (await people(3)) as [Device, Device, Device];
  // To this device the name comes from a member who did not start the group.
  carol.fetch = async (input, init) => {
    const answer = await globalThis.fetch(input, init);
    if (init?.method !== "GET" || !String(input).endsWith("/queue")) return answer;
    const text = await answer.text();
    const founder = (account: string) => `"founder":"${account}"`;
    const { accountText } = bob.session;
    return new Response(text.replace(founder(alice.session.accountText), founder(accountText)), {
      headers: answer.headers,
    });
  };
  carol.stop();
  const id = await startGroup(alice, [bob, carol], "Choir");
  await alice.say(id, "Hello.");
  for (const device of [bob, carol]) await device.sync();
  expect(await bob.shown(id)).toEqual(["name: Choir", "received: Hello."]);
  expect(await carol.shown(id)).toEqual(["received: Hello."]);
});
