// A post with images against the real hub and its hosted provider: an
// author publishes it through the client's own `publishPost`, and a reader,
// through the session the app uses on the web build's environment, sees it
// in the following feed with its images in order, and the image store
// downloads and verifies each one. A provider that serves other bytes than
// the signed ones ends in the stated failure, not in a picture. A new
// account that follows nobody sees the images of its own post after its
// empty feed. Run with `pnpm test:hub`.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { headerSize } from "@whitespace/crypto/image-header";
import { authorOf, imageAuthor } from "@whitespace/crypto/test-author";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { scene } from "@whitespace/crypto/test-png";
import { IDBFactory } from "fake-indexeddb";
import type { ImageDecoder, PostImage } from "../images/read";
import { type AccountApi, SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { ImageState } from "../state/images";
import { nodeFetch } from "../testing/nodeFetch";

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

/** Node has no image decoder: this one reads the size from the header the store already checked. */
const decoded: string[] = [];
const nodeDecoder: ImageDecoder = async (bytes, mediaType) => {
  const size = headerSize(bytes, mediaType);
  if (size === null) return null;
  const uri = `decoded:${decoded.length}`;
  decoded.push(uri);
  return { uri, ...size, bytes: bytes.length, release: () => {} };
};

const PICTURES = [
  { bytes: scene(320, 400, 0), width: 320, height: 400, altText: "Green hills under a pale sun." },
  { bytes: scene(480, 270, 2), width: 480, height: 270, altText: "A misty ridge at noon." },
];

beforeAll(async () => {
  hub = await startHub();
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

/** A new account in a browser profile of its own, and the store the app keeps its keys in. */
async function newAccount() {
  globals.indexedDB = new IDBFactory();
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  const session = new SessionController({
    ...env,
    loadCore: async () => core,
    decodeImage: nodeDecoder,
  });
  await session.start();
  await session.create();
  const state = session.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  return { api: state.api, store: env.store };
}

/** A reader in a browser profile of its own, following `author`. */
async function reader(author: string): Promise<AccountApi> {
  const { api } = await newAccount();
  expect(await api.setFollow(author, true)).toEqual({ ok: true, value: null });
  return api;
}

/** The images of the newest post in `api`'s feed, in the order the post shows them. */
async function feedImages(api: AccountApi): Promise<PostImage[]> {
  const page = await api.readFeed(null);
  if (!page.ok) throw new Error(page.problem.kind);
  const [post] = page.value.posts;
  if (post === undefined) throw new Error("the feed is empty");
  if (post.kind !== "text") throw new Error(`the post is ${post.kind}`);
  return post.parts.flatMap((part) => (part.kind === "image" ? [part.image] : []));
}

/** What the store shows for `image` once its download settled. */
function settled(api: AccountApi, image: PostImage): Promise<ImageState> {
  const { images } = storesFor(api);
  return new Promise((resolve) => {
    const check = () => {
      const state = images.stateOf(image);
      if (state.kind === "shown" || state.kind === "failed") {
        stop();
        resolve(state);
      }
    };
    const stop = images.subscribe(check);
    images.want(image);
    check();
  });
}

it("shows another account's post in the feed with its images, each verified and decoded", async () => {
  const crypto = await core.loadCrypto();
  const author = await imageAuthor(crypto, running(), { handle: "hills.one", name: "Hills One" });
  const published = await author.publish("Two views from the ridge.", PICTURES);
  expect(published.kind).toBe("published");

  const api = await reader(author.account);
  const images = await feedImages(api);
  expect(images.map(({ altText, mediaType, ratio }) => ({ altText, mediaType, ratio }))).toEqual([
    { altText: "Green hills under a pale sun.", mediaType: "image/png", ratio: 4 / 5 },
    { altText: "A misty ridge at noon.", mediaType: "image/png", ratio: 16 / 9 },
  ]);
  for (const [index, image] of images.entries()) {
    expect(await settled(api, image)).toEqual({
      kind: "shown",
      uri: expect.stringMatching(/^decoded:/),
      width: PICTURES[index]?.width,
      height: PICTURES[index]?.height,
      // The hub's hints are the size its scan read from the same bytes.
      hintsFit: true,
    });
  }
});

it("refuses an image whose provider serves other bytes, and offers no second try", async () => {
  const crypto = await core.loadCrypto();
  const author = await imageAuthor(crypto, running(), { handle: "hills.two", name: "Hills Two" });
  expect((await author.publish("Altered on the way.", PICTURES.slice(0, 1))).kind).toBe(
    "published",
  );
  const api = await reader(author.account);
  const [image] = await feedImages(api);
  if (image === undefined) throw new Error("the post has no image");

  // A provider, or anyone on the way, that changes one byte of the object.
  const altering: FetchFunction = async (input, init) => {
    const answer = await nodeFetch(input, init);
    if (!new URL(String(input)).pathname.includes("/v1/objects/")) return answer;
    const bytes = new Uint8Array(await answer.arrayBuffer());
    bytes[bytes.length - 20] = (bytes[bytes.length - 20] ?? 0) ^ 0xff;
    return new Response(bytes, { status: answer.status, headers: answer.headers });
  };
  globals.fetch = altering;
  try {
    const before = decoded.length;
    expect(await settled(api, image)).toEqual({ kind: "failed", failure: "altered", retry: false });
    expect(decoded).toHaveLength(before);
  } finally {
    globals.fetch = nodeFetch;
  }
});

it("shows the image of a new account's own post after its empty feed", async () => {
  const crypto = await core.loadCrypto();
  const { api, store } = await newAccount();
  // The test publishes as the account the app stored, from its own process.
  const session = await core.loadSession(crypto, store, running().rootKey);
  if (session === null) throw new Error("the app stored no session");
  const me = authorOf(crypto, running().url, session);
  expect((await me.publish("My own view.", PICTURES.slice(0, 1))).kind).toBe("published");

  // The account follows nobody: the hub sends no key certificate with an
  // empty feed.
  expect(await api.readFeed(null)).toEqual({ ok: true, value: { posts: [], nextCursor: null } });
  const page = await api.readPosts(null);
  if (!page.ok) throw new Error(page.problem.kind);
  const [post] = page.value.posts;
  if (post?.kind !== "text") throw new Error(`the post is ${post?.kind}`);
  const [image] = post.parts.flatMap((part) => (part.kind === "image" ? [part.image] : []));
  if (image === undefined) throw new Error("the post has no image");
  expect(await settled(api, image)).toEqual({
    kind: "shown",
    uri: expect.stringMatching(/^decoded:/),
    width: PICTURES[0]?.width,
    height: PICTURES[0]?.height,
    hintsFit: true,
  });
});
