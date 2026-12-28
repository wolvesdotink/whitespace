// Posts with images against the real hub and its hosted provider: the hub
// grants, the provider stores, the hub scans and registers, publishes, and
// another account verifies the post and downloads the same bytes. Every
// lost answer converges on one manifest, one post and one stored object.

import { readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  abandonPost,
  type Clock,
  createAccount,
  directoryAddresses,
  downloadImage,
  fromBase64,
  hintsFit,
  imagesOf,
  loadCrypto,
  MemorySecretStore,
  type PendingPost,
  type PublishResult,
  preparePost,
  publishPost,
  revisePost,
  type Session,
  systemClock,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import {
  type GrantProvider,
  OriginalUpload,
  POST_SETTLED_SECS,
  type UploadState,
} from "../src/publish.ts";
import { Drafts } from "./drafts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { exifLocation, png } from "./png.ts";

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

interface Account {
  session: Session;
  client: ApiClient;
}

async function newAccount(): Promise<Account> {
  const created = await createAccount(crypto, {
    baseUrl: running().url,
    hubRootKey: running().rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  return { session: created.session, client: created.client };
}

/**
 * How many object files the provider keeps. test_hub.rs keeps its storage
 * in the temp dir; the files have names of the provider's own.
 */
function storedObjects(): number {
  return readdirSync(join(tmpdir(), `${running().database}_storage`, "objects")).length;
}

function draftOf(image: Uint8Array, text = "A picture from the hub test.") {
  return {
    blocks: [
      { kind: "text" as const, text },
      {
        kind: "image" as const,
        image: {
          contentId: crypto.contentId(image),
          size: image.length,
          mediaType: "image/png",
          width: 16,
          height: 16,
          aspectRatio: 1 as const,
          altText: "Coloured stripes.",
        },
      },
    ],
    language: "en",
  };
}

function prepared(image: Uint8Array): PendingPost {
  const result = preparePost(crypto, draftOf(image));
  if (!result.ok) throw new Error(`the draft is refused: ${result.fault.code}`);
  return result.pending;
}

/** Each request the transport sent, as `METHOD path`, hub and provider alike. */
type Log = string[];

/**
 * A transport to the hub and the provider that applies every request and
 * then, for the first request whose `METHOD path` starts with `cut`, throws
 * away the answer, as a dropped connection does.
 */
function transport(log: Log, cut?: string): FetchFunction {
  let pending = cut;
  return async (input, init) => {
    const url = new URL(String(input));
    const key = `${init.method ?? "GET"} ${url.pathname}`;
    log.push(key);
    const response = await fetch(url, init);
    if (pending !== undefined && key.startsWith(pending)) {
      pending = undefined;
      await response.arrayBuffer();
      throw new TypeError("the connection broke");
    }
    return response;
  };
}

/**
 * Publishes a value: `pending`, put in `drafts`, or with none what `drafts`
 * holds. `images` are the bytes the person picked, one or several.
 */
function publisher(
  account: Account,
  images: Uint8Array | readonly Uint8Array[],
  fetch: FetchFunction,
  drafts = new Drafts(),
) {
  const client = createApiClient({
    baseUrl: running().url,
    allowCleartextSigning: true,
    signer: account.session.signer(),
    fetch,
  });
  const byId = new Map(
    (images instanceof Uint8Array ? [images] : images).map((b) => [crypto.contentIdText(b), b]),
  );
  return (pending?: PendingPost) =>
    publishPost({
      crypto,
      session: account.session,
      client,
      fetch,
      clock: systemClock,
      pending: pending === undefined ? drafts.current() : drafts.put(pending),
      bytes: async (id) => byId.get(id) ?? new Uint8Array(),
      save: drafts.save,
    });
}

function abandon(
  account: Account,
  pending: PendingPost,
  drafts = new Drafts(),
  clock: Clock = systemClock,
) {
  return abandonPost({
    client: account.client,
    clock,
    pending: drafts.put(pending),
    save: drafts.save,
  });
}

/**
 * A transport that holds the first request whose `METHOD path` starts with
 * `held` until `release` is called, as a slow network does, and then sends
 * it as signed. `arrived` resolves when the request is held.
 */
function holding(held: string) {
  let release: () => void = () => undefined;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let reached: () => void = () => undefined;
  const arrived = new Promise<void>((resolve) => {
    reached = resolve;
  });
  let waiting = true;
  const fetch: FetchFunction = async (input, init) => {
    const url = new URL(String(input));
    if (waiting && `${init.method ?? "GET"} ${url.pathname}`.startsWith(held)) {
      waiting = false;
      reached();
      await gate;
    }
    return globalThis.fetch(url, init);
  };
  return { fetch, arrived, release: () => release() };
}

/** Whether the hub serves the manifest `id` to its account. */
async function served(account: Account, id: string): Promise<boolean> {
  const read = await account.client.get("/media/manifests/{manifest_id}", {
    path: { manifest_id: id },
  });
  if (read.ok) return true;
  if (read.error.kind === "problem" && read.error.is("manifest_not_found")) return false;
  throw new Error(read.error.message);
}

function expectPublished(result: PublishResult): Extract<PublishResult, { kind: "published" }> {
  if (result.kind !== "published") {
    throw new Error(`expected published, got ${JSON.stringify(result)}`);
  }
  return result;
}

/**
 * What the hub and the provider hold for `account` once `image` was
 * published: one post, the manifest it names (the only one any request
 * named), and one object more than the `stored` before, which the
 * provider serves.
 */
async function expectOneOfEach(
  account: Account,
  log: Log,
  image: Uint8Array,
  postId: string,
  stored: number,
) {
  const posts = await account.client.get("/posts/by-account/{account}", {
    path: { account: account.session.accountText },
  });
  if (!posts.ok) throw new Error(posts.error.message);
  expect(posts.data.posts.map((post) => post.post_id)).toEqual([postId]);
  const manifests = new Set(
    log.filter((key) => key.startsWith("PUT /media/manifests/")).map((key) => key.slice(4)),
  );
  expect(manifests.size).toBe(1);
  const [manifest] = [...manifests];
  const read = await account.client.get("/media/manifests/{manifest_id}", {
    path: { manifest_id: String(manifest?.split("/").pop()) },
  });
  expect(read.ok).toBe(true);
  expect(log.filter((key) => key.startsWith("PUT /posts/"))).not.toHaveLength(0);
  expect(new Set(log.filter((key) => key.startsWith("PUT /posts/"))).size).toBe(1);
  expect(storedObjects()).toBe(stored + 1);
  const held = await fetch(
    `${running().url}/hosted-storage/v1/objects/${crypto.contentIdText(image)}`,
    { method: "HEAD" },
  );
  expect(held.status).toBe(200);
}

test("one account publishes an image, a follower verifies the post and downloads the same bytes", async () => {
  const [author, reader] = await Promise.all([newAccount(), newAccount()]);
  const image = png(16, 16, 1);
  const before = storedObjects();
  const log: Log = [];
  const result = expectPublished(await publisher(author, image, transport(log))(prepared(image)));
  await expectOneOfEach(author, log, image, result.postId, before);

  // Publishing the published value again only asks the hub for the post
  // once more, and the hub answers with the same post.
  const again: Log = [];
  const repeated = expectPublished(
    await publisher(author, image, transport(again))(result.pending),
  );
  expect(repeated.postId).toBe(result.postId);
  expect(again).toEqual([`PUT /posts/${result.postId}`]);

  const followed = await reader.client.put("/social/following/{account}", {
    path: { account: author.session.accountText },
  });
  if (!followed.ok) throw new Error(followed.error.message);
  const feed = await reader.client.get("/posts/feed");
  if (!feed.ok) throw new Error(feed.error.message);
  const [view] = feed.data.posts;
  if (view === undefined) throw new Error("the feed is empty");
  expect(view.post_id).toBe(result.postId);

  const viewer = crypto.createViewerState(running().rootKey, systemClock);
  for (const certificate of feed.data.directory.hub_key_certificates) {
    viewer.addHubKeyCertificate(fromBase64(certificate));
  }
  const rootKey = await reader.client.get("/directory/accounts/{account}/root-key", {
    path: { account: author.session.accountText },
  });
  if (!rootKey.ok) throw new Error(rootKey.error.message);
  viewer.pinRootKey(author.session.account, fromBase64(rootKey.data.statement), []);
  if (view.manifest == null) throw new Error("the post names no manifest");
  const post = viewer.verifyPost({
    record: fromBase64(view.publication),
    post: fromBase64(view.post),
    manifest: fromBase64(view.manifest),
    standings: feed.data.directory.key_standings.map((standing) => fromBase64(standing)),
  });
  const [shown] = imagesOf(post, view.display_hints);
  if (shown === undefined) throw new Error("the post has no image");
  expect(shown).toMatchObject({
    original: crypto.contentIdText(image),
    size: image.length,
    mediaType: "image/png",
    altText: "Coloured stripes.",
    aspectRatio: 1,
  });
  // The hub scanned the bytes: its hints fit the image.
  if (shown.hub === null) throw new Error("the hub sent no display hints");
  expect(hintsFit(shown.hub, 16, 16)).toBe(true);

  const downloaded = await downloadImage({
    crypto,
    image: shown,
    addresses: directoryAddresses(createApiClient({ baseUrl: running().url }), viewer),
  });
  if (!downloaded.ok) throw new Error(`no download: ${JSON.stringify(downloaded.attempts)}`);
  expect(downloaded.mediaType).toBe("image/png");
  expect(Buffer.from(downloaded.bytes).equals(Buffer.from(image))).toBe(true);
});

test.each([
  ["the grant", "POST /media/grants"],
  ["the upload", "POST /hosted-storage/v1/uploads"],
  ["the registration", "PUT /media/manifests/"],
  ["the publication", "PUT /posts/"],
])("a lost answer to %s converges on one manifest, one post and one object", async (_, cut) => {
  const author = await newAccount();
  const image = png(16, 16, 10 + cut.length);
  const before = storedObjects();
  const log: Log = [];
  const run = publisher(author, image, transport(log, cut));
  let result = await run(prepared(image));
  if (cut.includes("uploads")) {
    // A lost upload answer is settled in the same run: the provider
    // answers a HEAD that it holds the object.
    expect(result.kind).toBe("published");
    expect(log).toContain(`HEAD /hosted-storage/v1/objects/${crypto.contentIdText(image)}`);
  } else {
    if (result.kind !== "retry") throw new Error(`expected retry, got ${result.kind}`);
    expect(result.reason).toBe("network");
    result = await run(result.pending);
  }
  const published = expectPublished(result);
  expect(log.filter((key) => key.startsWith(cut)).length).toBeGreaterThan(0);
  await expectOneOfEach(author, log, image, published.postId, before);
});

test("an image with location metadata is refused, naming the object", async () => {
  const author = await newAccount();
  const image = png(16, 16, 3, [exifLocation()]);
  const result = await publisher(author, image, transport([]))(prepared(image));
  expect(result).toMatchObject({
    kind: "refused",
    refusal: { code: "image_location_metadata", objects: [crypto.contentIdText(image)] },
  });
});

test("a video goes up in parts of 4 MiB, and goes on from the middle of one after a cut", async () => {
  const { client } = await newAccount();
  const mib = 1 << 20;
  const film = new Uint8Array(9 * mib).map((_, i) => (i * 31 + (i >> 12)) % 251);
  const id = crypto.contentIdText(film);
  const parts: [from: number, status: number][] = [];
  const upload = async (input: string, init: RequestInit) => {
    const from = new Headers(init.headers).get("Whitespace-Upload-Offset");
    if (from === null || !(init.body instanceof Blob)) return fetch(input, init);
    // Of the second part one MiB arrives, and no answer comes back.
    const cut = parts.length === 1;
    const response = await fetch(input, cut ? { ...init, body: init.body.slice(0, mib) } : init);
    parts.push([Number(from) / mib, response.status]);
    if (cut) throw new TypeError("the connection broke");
    return response;
  };
  let state: UploadState = { step: "needs_grant", altered: 0 };
  let provider: GrantProvider | null = null;
  const run = new OriginalUpload({
    crypto,
    client,
    fetch: upload,
    clock: systemClock,
    contentId: id,
    size: film.length,
    mediaType: "video/mp4",
    bytes: async () => new Blob([film]),
    state: () => state,
    setState: async (next) => {
      state = next;
    },
    provider: () => provider,
    setProvider: async (next) => {
      provider = next;
    },
  });
  expect(await run.run()).toBeNull();
  expect(parts).toEqual([
    [0, 202],
    [4, 202],
    [5, 204],
  ]);
  // The provider checked the content id over all parts before it stored the object.
  const object = await fetch(`${running().url}/hosted-storage/v1/objects/${id}`, {
    method: "HEAD",
  });
  expect(object.headers.get("Content-Length")).toBe(String(film.length));
});

test("an abandoned post leaves no manifest at the hub", async () => {
  const author = await newAccount();
  const image = png(16, 16, 4);
  const log: Log = [];
  // The run registers the manifest and loses the answer to the publication.
  const result = await publisher(author, image, transport(log, "PUT /posts/"))(prepared(image));
  if (result.kind !== "retry") throw new Error(`expected retry, got ${result.kind}`);
  expect(result.pending.manifest).not.toBeNull();
  // The hub published the post, so the manifest stays, and abandoning says so.
  expect(await abandon(author, result.pending)).toEqual({
    kind: "published",
    postId: result.pending.post?.id ?? null,
  });

  // A post the hub never saw: the manifest goes.
  const other = png(16, 16, 5);
  const offline: FetchFunction = (input, init) => {
    if (init.method === "PUT" && new URL(String(input)).pathname.startsWith("/posts/")) {
      return Promise.reject(new TypeError("offline"));
    }
    return fetch(input, init);
  };
  const stopped = await publisher(author, other, offline)(prepared(other));
  if (stopped.kind !== "retry") throw new Error(`expected retry, got ${stopped.kind}`);
  const id = stopped.pending.manifest?.id;
  if (id === undefined) throw new Error("no manifest was registered");
  expect(await abandon(author, stopped.pending)).toEqual({ kind: "abandoned" });
  const read = await author.client.get("/media/manifests/{manifest_id}", {
    path: { manifest_id: id },
  });
  expect(!read.ok && read.error.kind === "problem" && read.error.is("manifest_not_found")).toBe(
    true,
  );
});

describe("a request still on its way when the post is given up", () => {
  test("an abandon during the registration leaves no manifest, and the late copy is refused", async () => {
    const author = await newAccount();
    const image = png(16, 16, 21);
    const drafts = new Drafts();
    const hold = holding("PUT /media/manifests/");
    const run = publisher(author, image, hold.fetch, drafts)(prepared(image));
    await hold.arrived;
    const id = drafts.current().manifest?.id;
    if (id === undefined) throw new Error("no manifest was signed");
    expect(await abandon(author, drafts.current(), drafts)).toEqual({ kind: "abandoned" });
    hold.release();
    // The held registration arrives after the deletion: manifest_deleted.
    expect(await run).toEqual({ kind: "superseded" });
    expect(await served(author, id)).toBe(false);
  });

  test("a revision during the registration leaves only the new manifest", async () => {
    const author = await newAccount();
    const [image, replacement] = [png(16, 16, 22), png(16, 16, 23)];
    const drafts = new Drafts();
    const hold = holding("PUT /media/manifests/");
    const first = publisher(author, image, hold.fetch, drafts)(prepared(image));
    await hold.arrived;
    const given = drafts.current().manifest?.id;
    if (given === undefined) throw new Error("no manifest was signed");
    const revised = revisePost(crypto, drafts.current(), draftOf(replacement));
    if (!revised.ok || !(await drafts.save(revised.pending))) throw new Error("not revised");
    const second = expectPublished(await publisher(author, [image, replacement], fetch, drafts)());
    hold.release();
    expect(await first).toEqual({ kind: "superseded" });
    expect(await served(author, given)).toBe(false);
    expect(await served(author, second.pending.manifest?.id ?? "")).toBe(true);
  });

  // The device clock at the abandon: 641 seconds ahead (past every bound the
  // device clock could set), and a day behind. The hub's clock decides, so
  // each waits about POST_SETTLED_SECS and then finds the post.
  test.each([
    ["641 seconds ahead", 641],
    ["a day behind", -86_400],
  ])(
    "a text post on its way is not called abandoned with the device clock %s, and is published once it lands",
    async (_, skew) => {
      const author = await newAccount();
      const drafts = new Drafts();
      const hold = holding("PUT /posts/");
      const text = preparePost(crypto, { blocks: [{ kind: "text", text: "Still on its way." }] });
      if (!text.ok) throw new Error(text.fault.code);
      const run = publisher(author, [], hold.fetch, drafts)(text.pending);
      await hold.arrived;
      const skewed: Clock = () => unixSeconds(systemClock() + skew);
      const during = await abandon(author, drafts.current(), drafts, skewed);
      if (during.kind !== "in_flight") throw new Error(`expected in_flight, got ${during.kind}`);
      expect(during.after).toBeGreaterThan(POST_SETTLED_SECS - 10);
      expect(during.after).toBeLessThanOrEqual(POST_SETTLED_SECS + 1);
      hold.release();
      const published = expectPublished(await run);
      expect(await abandon(author, drafts.current(), drafts, skewed)).toEqual({
        kind: "published",
        postId: published.postId,
      });
    },
  );

  test("a post with images that lands after its manifest was deleted is refused", async () => {
    const author = await newAccount();
    const image = png(16, 16, 24);
    const drafts = new Drafts();
    const hold = holding("PUT /posts/");
    const run = publisher(author, image, hold.fetch, drafts)(prepared(image));
    await hold.arrived;
    const postId = drafts.current().post?.id;
    if (postId === undefined) throw new Error("no post was signed");
    // No wait: the manifest's deletion stops the late copy.
    expect(await abandon(author, drafts.current(), drafts)).toEqual({ kind: "abandoned" });
    hold.release();
    expect(await run).toEqual({ kind: "superseded" });
    const read = await author.client.get("/posts/{post_id}", { path: { post_id: postId } });
    expect(!read.ok && read.error.kind === "problem" && read.error.is("post_not_found")).toBe(true);
  });
});
