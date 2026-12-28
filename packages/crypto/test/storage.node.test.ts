// A person's own storage node, with nothing stood in for: the hub, the real
// ws-node with a database of its own, and HTTPS between them. Run it with
// `pnpm test:node`, which makes the container it needs (storage-node.sh).

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, readFileSync } from "node:fs";
import { request } from "node:http";
import { createServer, type Server } from "node:https";
import { createInterface } from "node:readline";
import { headerSize } from "../src/imageHeader.ts";
import {
  createAccount,
  type DerivedObject,
  type DownloadResult,
  directoryAddresses,
  downloadImage,
  fromBase64,
  fromHex,
  imagesOf,
  loadCrypto,
  loadRootKey,
  MemorySecretStore,
  type ProviderAddresses,
  type RootKey,
  readPlayback,
  StaffClient,
  systemClock,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Author, authorOf, soundOf } from "./author.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { png } from "./png.ts";

const ADDRESS = "https://node.example.org";
const nodeDatabase = { DATABASE_URL: "postgres://postgres@database/node" };

let crypto: WhitespaceCrypto;
let hub: TestHub;
let computer: Computer;
let moderator: StaffClient;

beforeAll(async () => {
  crypto = await loadCrypto();
  const staffKey = crypto.generateStaffKey();
  hub = await startHub({
    command: "/built/examples/test_hub",
    args: ["--handlers"],
    // Its database goes with the container.
    dropDatabase: async () => undefined,
    env: { WS_TEST_HUB_NODES: "yes", WS_STAFF_FIRST_OWNER_KEY: staffKey.verifyingKeyText },
  });
  moderator = new StaffClient({
    baseUrl: hub.url,
    signer: staffKey.staffSigner({ hubRootKey: hub.rootKey, staffId: hub.firstOwner ?? "" }),
    allowCleartextSigning: true,
  });
  computer = new Computer();
});

afterAll(async () => {
  await computer.stop();
  await stopAllHubs();
});

/** The person's computer: ws-node, and what ends TLS in front of it. */
class Computer {
  /** The batch of every lease the node acknowledged. The hub sends one lease in each. */
  readonly leases: Buffer[] = [];
  #took = () => {};
  #heard: (line: string) => void = () => {};
  #node: ChildProcess | undefined;
  #front: Server | undefined;

  /** Turns it on, with room for `most` bytes of each account. */
  async start(most = 2 ** 30): Promise<void> {
    mkdirSync("/tmp/node", { recursive: true });
    const node = spawn("/built/ws-node", {
      env: {
        ...process.env,
        ...nodeDatabase,
        WS_NODE_DIR: "/tmp/node",
        WS_NODE_HUB_BASE: hub.url,
        WS_NODE_MAX_ACCOUNT_BYTES: String(most),
      },
      stdio: ["ignore", "pipe", "inherit"],
    });
    this.#node = node;
    createInterface({ input: node.stdout }).on("line", (line) => this.#heard(line));
    const listening = this.logged("ws-node listening");
    const tls = { key: readFileSync("/work/node.key"), cert: readFileSync("/work/node.crt") };
    this.#front = createServer(tls, (incoming, answer) => {
      const { method, url: path, headers } = incoming;
      const onward = request({ host: "127.0.0.1", port: 8070, method, path, headers }, (got) => {
        answer.writeHead(got.statusCode ?? 502, got.headers);
        got.pipe(answer);
        if (path !== "/v1/leases" || got.statusCode !== 200) return;
        const said: Buffer[] = [];
        got.on("data", (part: Buffer) => said.push(part));
        got.on("end", () => {
          // Binding section 6.3: after the version and the count, the tag of
          // the first result. A refusal, tag 2, comes with status 200 too.
          if (Buffer.concat(said)[3] !== 1) return;
          this.leases.push(Buffer.concat(body));
          this.#took();
        });
      });
      const body: Buffer[] = [];
      incoming.on("data", (part: Buffer) => body.push(part));
      onward.on("error", () => answer.destroy());
      incoming.pipe(onward);
    }).listen(443);
    await listening;
  }

  /** Resolves once the node logs a line with `text`. */
  logged(text: string): Promise<void> {
    return new Promise((resolve) => {
      this.#heard = (line) => line.includes(text) && resolve();
    });
  }

  async stop(): Promise<void> {
    if (this.#node === undefined || this.#front === undefined) return;
    const ended = [once(this.#node, "exit"), once(this.#front, "close")];
    this.#node.kill("SIGTERM");
    this.#front.close();
    this.#front.closeAllConnections();
    await Promise.all(ended);
  }

  /** Resolves with the next lease that names `image`, and says whether one before it names `gone`. */
  async renewed(image: Uint8Array, gone = image): Promise<boolean> {
    const from = this.leases.length;
    const names = (one: Uint8Array) =>
      this.leases.slice(from).some((lease) => lease.includes(Buffer.from(crypto.contentId(one))));
    while (!names(image)) {
      await new Promise<void>((resolve) => {
        this.#took = resolve;
      });
    }
    return names(gone);
  }

  /** Resolves once the hub renews `other` and `image` no more: a round renews every lease. */
  async forgotten(image: Uint8Array, other: Uint8Array): Promise<void> {
    for (let without = 0; without < 3; without += 1) {
      if (await this.renewed(other, image)) without = -1;
    }
  }
}

interface Person extends Author {
  readonly rootKey: RootKey;
}

async function person(): Promise<Person> {
  const store = new MemorySecretStore();
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const rootKey = await loadRootKey(crypto, store);
  if (rootKey === null) throw new Error("no root key");
  return { rootKey, ...authorOf(crypto, hub.url, created.session) };
}

/** What a command of the computer prints. */
function command(...args: string[]): string {
  const env = { ...process.env, ...nodeDatabase };
  return execFileSync("/built/ws-node", args, { env, encoding: "utf8" });
}

/** The connect code for `account`, whom the computer serves from then on. */
function serve({ session }: Person): string {
  const hubId = toHex(crypto.hubAudience(hub.rootKey));
  return command("--connect", hubId, session.accountText, ADDRESS);
}

/** Connects the computer with the code its own command prints, once `ready` resolves. */
async function connect(owner: Person, ready: Promise<void>): Promise<void> {
  for (;;) {
    const code = serve(owner);
    await ready;
    const connected = await owner.client.post("/media/nodes", { body: { code } });
    if (connected.ok) return;
    const { error } = connected;
    // The hub takes one code of a node in each second. A fresh one is newer.
    if (error.kind === "problem" && error.is("expired")) continue;
    throw new Error(`not connected: ${JSON.stringify(error)}`);
  }
}

/** The post id, once the hub published `image`. */
async function publish(by: Person, image: Uint8Array): Promise<string> {
  const result = await by.publish("From home.", [{ bytes: image, width: 16, height: 16 }]);
  if (result.kind !== "published") throw new Error(`not published: ${JSON.stringify(result)}`);
  return result.postId;
}

/** Publishes a file of sound, which the hub sends on in pieces, and answers its clean copy. */
async function publishSound(by: Person, name: string): Promise<Uint8Array> {
  const file = readFileSync(`../../crates/ws-video/tests/fixtures/${name}`);
  const sound = soundOf(crypto, new Uint8Array(file));
  const result = await by.publish("Listen.", [], undefined, sound);
  if (result.kind !== "published") throw new Error(`not published: ${JSON.stringify(result)}`);
  return sound.bytes;
}

/** A post as `reader` gets and verifies it, or `null` once it is gone. */
async function opened(reader: Person, author: Person, postId: string) {
  const answer = await reader.client.get("/posts/{post_id}", { path: { post_id: postId } });
  if (!answer.ok) {
    if (answer.error.kind === "problem" && answer.error.is("post_not_found")) return null;
    throw new Error(answer.error.message);
  }
  const { directory, ...post } = answer.data;
  const viewer = crypto.createViewerState(hub.rootKey, systemClock);
  for (const certificate of directory.hub_key_certificates) {
    viewer.addHubKeyCertificate(fromBase64(certificate));
  }
  const rootKey = await reader.client.get("/directory/accounts/{account}/root-key", {
    path: { account: author.session.accountText },
  });
  if (!rootKey.ok) throw new Error(rootKey.error.message);
  viewer.pinRootKey(author.session.account, fromBase64(rootKey.data.statement), []);
  const signed = {
    record: fromBase64(post.publication),
    post: fromBase64(post.post),
    manifest: fromBase64(post.manifest ?? ""),
    standings: directory.key_standings.map((standing) => fromBase64(standing)),
    requestedPost: fromHex(postId),
  };
  const addresses = directoryAddresses(reader.client, viewer);
  return { post, viewer, signed, verified: viewer.verifyPost(signed), addresses };
}

/** What `reader` sees of the photo of a post: its bytes, `placeholder`, or `gone` with the post. */
async function read(reader: Person, author: Person, postId: string) {
  const shown = await opened(reader, author, postId);
  if (shown === null) return "gone";
  const [image] = imagesOf(shown.verified, shown.post.display_hints);
  if (image === undefined) throw new Error("the post has no photo");
  const got = await downloadImage({ crypto, image, addresses: shown.addresses });
  return got.ok ? Buffer.from(got.bytes) : "placeholder";
}

/** What a player may load of the video of a post, and how it does. */
async function watched(reader: Person, author: Person, postId: string) {
  const shown = await opened(reader, author, postId);
  const [derived] = shown?.post.derivations ?? [];
  const original = shown?.verified.blocks.find((block) => block.recordingOriginal !== null);
  if (shown === null || derived === undefined) throw new Error("the post has no video");
  const { viewer, signed, addresses } = shown;
  const source = original?.recordingOriginal ?? "";
  const objects = viewer.verifyDerivation(signed, source, fromBase64(derived.derivation));
  const locations = derived.locations.map((location) => location.provider_id);
  const from =
    (at: ProviderAddresses) =>
    ({ contentId, size }: DerivedObject) => {
      const image = { original: contentId, size, mediaType: null, locations };
      return downloadImage({ crypto, image, addresses: at });
    };
  const relay = `${hub.url}/media/relay/${postId}`;
  return { source, objects, direct: from(addresses), relayed: from(async () => [relay]) };
}

/** The pieces of the smallest version of a video, and how many versions `load` finds. */
async function playable({ objects }: Watched, load: Watched["direct"]) {
  const read = await readPlayback(objects, load);
  if (read.kind !== "ready") throw new Error(`it does not play: ${JSON.stringify(read)}`);
  const [{ init, segments }] = read.versions;
  return { versions: read.versions.length, pieces: [init, ...segments.map((one) => one.object)] };
}

type Watched = Awaited<ReturnType<typeof watched>>;

/** The hub's record of the computer, once it says that it refuses `owner`, or no longer does. */
async function told(owner: Person, refuses: boolean) {
  for (;;) {
    const record = await owner.client.get("/media/nodes");
    if (!record.ok || record.data.node === null) throw new Error("no computer is connected");
    if ((record.data.node.refused_until !== null) === refuses) return record.data.node;
  }
}

/** Has `reporter` report a post, and answers the case. */
async function reported(reporter: Person, postId: string): Promise<string> {
  const report = await reporter.client.post("/moderation/reports", {
    body: { post_id: postId, category: "other", ground: "guideline", explanation: "Look at it." },
  });
  if (!report.ok) throw new Error(report.error.message);
  const queue = await moderator.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  return queue.data.cases[0]?.case_id ?? "";
}

/** Has a moderator close a case without a measure. */
async function closed(caseId: string): Promise<void> {
  const decision = { outcome: "no_action", explanation: "Nothing here breaks a rule." } as const;
  const decided = await moderator.decide(caseId, decision);
  if (!decided.ok) throw new Error(decided.error.message);
}

/** Has `reporter` report a post, and a moderator see the preview of its photo and close the case. */
async function moderated(reporter: Person, postId: string, image: Uint8Array): Promise<void> {
  const caseId = await reported(reporter, postId);
  const id = crypto.contentIdText(image);
  expect((await moderator.caseImage(caseId, id)).status).toBe(404);
  const preview = await moderator.casePreview(caseId, id);
  expect(preview && headerSize(preview, "image/webp")).toEqual({ width: 16, height: 16 });
  await closed(caseId);
}

/** Whether the computer serves the file to whoever knows its content id. */
async function held(file: Uint8Array): Promise<boolean> {
  const url = `${ADDRESS}/v1/objects/${crypto.contentIdText(file)}`;
  return (await fetch(url, { method: "HEAD" })).status === 200;
}

test("a person's photos live on their computer, from connecting it to deleting the account", async () => {
  await computer.start();
  const [author, reader] = await Promise.all([person(), person()]);
  await connect(author, computer.logged("learned hub key certificates"));
  // The reader's photo is there too: its renewals show when the hub ends the author's.
  await connect(reader, Promise.resolve());
  const [first, second, third, other] = [
    png(16, 16, 1),
    png(16, 16, 2),
    png(16, 16, 3),
    png(16, 16, 4),
  ];
  await publish(reader, other);

  const postId = await publish(author, first);
  expect(await held(first)).toBe(true);
  expect(await read(reader, author, postId)).toEqual(Buffer.from(first));

  await computer.stop();
  expect(await read(reader, author, postId)).toBe("placeholder");
  await expect(publish(author, second)).rejects.toThrow("node_off");
  await moderated(reader, postId, first);

  // Back on, it gets its leases again, and new photos.
  await computer.start();
  await computer.renewed(first);
  expect(await read(reader, author, postId)).toEqual(Buffer.from(first));
  const secondId = await publish(author, second);

  // Disconnected, it keeps what it has, and new photos go to the hub.
  const disconnected = await author.client.delete("/media/nodes");
  if (!disconnected.ok) throw new Error(disconnected.error.message);
  const thirdId = await publish(author, third);
  expect(await held(third)).toBe(false);
  expect(await read(reader, author, thirdId)).toEqual(Buffer.from(third));
  await computer.renewed(first);
  expect(await read(reader, author, postId)).toEqual(Buffer.from(first));

  const deleted = await author.client.delete("/posts/{post_id}", { path: { post_id: postId } });
  if (!deleted.ok) throw new Error(deleted.error.message);
  await computer.forgotten(first, second);
  expect(await read(reader, author, postId)).toBe("gone");
  expect(await read(reader, author, secondId)).toEqual(Buffer.from(second));

  const { account, accountText } = author.session;
  const ended = await author.client.post("/identity/accounts/{account}/deletion", {
    path: { account: accountText },
    body: author.rootKey.deleteAccount(account, hub.rootKey, systemClock()).body,
  });
  if (!ended.ok) throw new Error(ended.error.message);
  await computer.forgotten(second, other);
  expect(await read(reader, author, secondId)).toBe("gone");
});

test("a computer that stops serving a person refuses new photos and keeps the old ones", async () => {
  const author = await person();
  await connect(author, Promise.resolve());
  const [old, refused] = [png(16, 16, 5), png(16, 16, 6)];
  await publish(author, old);

  command("--disconnect", author.session.accountText);
  await expect(publish(author, refused)).rejects.toThrow("node_refused");
  expect(await held(old)).toBe(true);
  // The hub hears it at the next renewal, and the computer still answers.
  expect((await told(author, true)).answering).toBe(true);

  // The hub needs no new code.
  serve(author);
  await told(author, false);
  await publish(author, refused);
  expect(await held(refused)).toBe(true);
});

test("a video plays from the computer, through the hub and for moderators, and goes with its post", async () => {
  const [author, reader] = await Promise.all([person(), person()]);
  await connect(author, Promise.resolve());
  await connect(reader, Promise.resolve());
  const other = png(16, 16, 7);
  await publish(reader, other);
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(`../../crates/modules/media/tests/fixtures/${name}`));
  const [file, poster] = [fixture("posted.mp4"), fixture("posted.jpg")];
  const published = await author.publish("Look.", [], { file, poster, altText: "Teal." });
  if (published.kind !== "published") throw new Error(`not published: ${published.kind}`);
  const { postId } = published;

  // It plays at once, and in four sizes once the hub had the smaller ones made.
  let video = await watched(reader, author, postId);
  while ((await playable(video, video.direct)).versions < 4) {
    video = await watched(reader, author, postId);
  }
  const { objects, source, direct, relayed } = video;
  for (const load of [direct, relayed]) {
    const loaded = await Promise.all(objects.map(load));
    expect(loaded.filter(({ ok }) => !ok)).toEqual([]);
  }
  const upload = await fetch(`${ADDRESS}/v1/objects/${source}`);
  const clean = new Uint8Array(await upload.arrayBuffer());
  const whole = { contentId: source, size: clean.length, playlist: false, locations: [] };
  expect(await relayed(whole)).toMatchObject({ ok: false, attempts: [{ status: 404 }] });

  // The hub keeps the smallest version, for moderators alone.
  const caseId = await reported(reader, postId);
  const inCase = async ({ contentId }: DerivedObject): Promise<DownloadResult> => {
    const answer = await moderator.caseImage(caseId, contentId);
    if (!answer.ok) return { ok: false, reason: "not_served", attempts: [] };
    return { ok: true, bytes: new Uint8Array(await answer.arrayBuffer()), mediaType: null };
  };
  const { pieces } = await playable(video, direct);
  const kept = async () => (await Promise.all(objects.map(inCase))).filter(({ ok }) => ok).length;
  // Beside the pieces its own playlist and the list of all versions.
  while ((await kept()) > pieces.length + 2);
  expect(await playable(video, inCase)).toEqual({ versions: 1, pieces });
  for (const piece of pieces) expect(await inCase(piece)).toMatchObject({ ok: true });
  for (const { contentId } of objects) {
    const stored = await fetch(`${hub.url}/hosted-storage/v1/objects/${contentId}`);
    expect(stored.status).toBe(404);
  }

  await closed(caseId);
  const deleted = await author.client.delete("/posts/{post_id}", { path: { post_id: postId } });
  if (!deleted.ok) throw new Error(deleted.error.message);
  await computer.forgotten(clean, other);
  expect(await opened(reader, author, postId)).toBeNull();
  const left = await Promise.all(objects.map(relayed));
  expect(left.filter(({ ok }) => ok)).toEqual([]);
  while ((await kept()) > 0);
});

test("a sound goes to the computer with its pieces, and a full computer says so", async () => {
  const author = await person();
  await connect(author, Promise.resolve());
  expect(await held(await publishSound(author, "sound.m4a"))).toBe(true);

  await computer.stop();
  await computer.start(1);
  await expect(publishSound(author, "loud_quiet.m4a")).rejects.toThrow("node_full");
});
