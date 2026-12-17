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
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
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

function publisher(account: Account, image: Uint8Array, fetch: FetchFunction) {
  const client = createApiClient({
    baseUrl: running().url,
    allowCleartextSigning: true,
    signer: account.session.signer(),
    fetch,
  });
  const drafts = new Drafts();
  return (pending: PendingPost) =>
    publishPost({
      crypto,
      session: account.session,
      client,
      fetch,
      clock: systemClock,
      pending: drafts.put(pending),
      bytes: async () => image,
      save: drafts.save,
    });
}

function abandon(account: Account, pending: PendingPost) {
  const drafts = new Drafts();
  return abandonPost({ client: account.client, pending: drafts.put(pending), save: drafts.save });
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
  viewer.pinRootKey(author.session.account, fromBase64(rootKey.data.statement));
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
