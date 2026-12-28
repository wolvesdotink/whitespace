// The composer's own road against the real hub and its hosted provider:
// picked files become copies on the device, the draft store publishes them
// through `publishPost`, and another account's client verifies and
// downloads them. One picked file carries GPS coordinates in its EXIF
// block: the hub refuses that file as it is, and takes the post whose copy
// of it the composer wrote. A sign-out with a post still on its way gives
// it up first, so the hub keeps no manifest of it. Run with `pnpm test:hub`.

import type { PublishProgress } from "@whitespace/crypto";
import * as core from "@whitespace/crypto";
import { headerSize } from "@whitespace/crypto/image-header";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { exifLocation, png, scene } from "@whitespace/crypto/test-png";
import { IDBFactory } from "fake-indexeddb";
import type { ImageDecoder, PostImage } from "../images/read";
import type { PickedPhoto } from "../photos/prepare";
import { type AccountApi, SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { ImageState } from "../state/images";
import { memoryApi } from "../testing/memoryApi";
import { nodeFetch } from "../testing/nodeFetch";
import { hasApp1, nodePhotoEncoder } from "../testing/nodePhotos";
import { ON_PROFILE, publishThrough } from "../testing/publish";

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

/** Every image the readers' store downloaded and verified, as the decoder got it. */
const downloaded: Uint8Array[] = [];
const nodeDecoder: ImageDecoder = async (bytes, mediaType) => {
  const size = headerSize(bytes, mediaType);
  if (size === null) return null;
  downloaded.push(bytes);
  return { uri: `decoded:${downloaded.length}`, ...size, bytes: bytes.length, release: () => {} };
};

/** A photo with GPS coordinates in an EXIF block, as a phone's camera writes one. */
const WITH_LOCATION = png(320, 240, 5, [exifLocation()]);
const RIDGE = scene(300, 400, 1);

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

/**
 * A new account in a browser profile of its own, whose picker answers
 * `picks` and whose encoder is the Node one; `written` gets its copies.
 */
async function newAccount(picks: readonly PickedPhoto[] = []) {
  globals.indexedDB = new IDBFactory();
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  const written: Uint8Array[] = [];
  const session = new SessionController({
    ...env,
    loadCore: async () => core,
    decodeImage: nodeDecoder,
    pickPhotos: async () => picks,
    encodePhoto: nodePhotoEncoder(written),
  });
  await session.start();
  await session.create();
  const state = session.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  return { api: state.api, session, written };
}

/** The images of the newest post in `api`'s feed, in the order the post shows them. */
async function feedImages(api: AccountApi): Promise<PostImage[]> {
  const page = await api.readFeed(null);
  if (!page.ok) throw new Error(page.problem.kind);
  const [post] = page.value.posts;
  if (post?.kind !== "text") throw new Error(`the post is ${post?.kind}`);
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

const contains = (haystack: Uint8Array, needle: Uint8Array) =>
  Buffer.from(haystack).includes(Buffer.from(needle));

it("refuses the picked file with GPS data as it is, and takes the composer's copy of it", async () => {
  const author = await newAccount([
    { name: "with-location.png", blob: new Blob([WITH_LOCATION]) },
    { name: "ridge.png", blob: new Blob([RIDGE]) },
  ]);
  const kit = author.api.photos;
  if (kit === undefined) throw new Error("no photo kit");

  // The control: the file's own bytes, as a client that uploads them would.
  const crypto = await core.loadCrypto();
  const raw = await publishThrough(
    author.api,
    {
      text: "",
      language: null,
      paidPartnership: false,
      recording: null,
      places: ON_PROFILE,
      commentsFrom: "everyone",
      topic: null,
      organisation: null,
      photos: [
        {
          contentId: crypto.contentIdText(WITH_LOCATION),
          size: WITH_LOCATION.length,
          mediaType: "image/png",
          width: 320,
          height: 240,
          aspect: 5,
          altText: "",
        },
      ],
    },
    async () => WITH_LOCATION,
  );
  expect(raw).toMatchObject({ kind: "refused", refusal: { code: "image_location_metadata" } });

  // The composer's road, from the picker on.
  const { draft } = storesFor(author.api);
  await draft.addPhotos(await kit.pick());
  expect(draft.getSnapshot().refused).toEqual([]);
  draft.setAltText("photo-1", "A test card in red and green.");
  draft.setAltText("photo-2", "Green hills under a pale sun.");
  draft.setText("Two pictures, no location.");
  draft.setPaidPartnership(true);
  // The memory API tells the same of the same post as the real core.
  const { publishPost } = author.api;
  const reports: PublishProgress[][] = [];
  jest.spyOn(author.api, "publishPost").mockImplementationOnce(async (run) => {
    const listen = () => {
      const heard: PublishProgress[] = [];
      reports.push(heard);
      return { onProgress: (progress: PublishProgress) => heard.push(progress) };
    };
    await memoryApi().api.publishPost({ ...run, save: async () => true, ...listen() });
    return publishPost({ ...run, ...listen() });
  });
  expect(await draft.publish("en")).toBe(true);
  const [memory, real] = reports;
  expect(real?.map(({ stage }) => stage)).toContain("uploading");
  expect(memory).toEqual(real);
  expect(author.written).toHaveLength(2);
  for (const copy of author.written) {
    expect(hasApp1(copy)).toBe(false);
    expect(contains(copy, WITH_LOCATION)).toBe(false);
  }

  // Another account follows the author and sees both, verified, and that
  // the post is advertising.
  const { api: readerApi } = await newAccount();
  expect(await readerApi.setFollow(author.api.account, true)).toEqual({ ok: true, value: null });
  expect(await readerApi.readFeed(null)).toMatchObject({
    value: { posts: [{ paidPartnership: true }] },
  });
  const images = await feedImages(readerApi);
  expect(images.map(({ altText, mediaType, ratio }) => ({ altText, mediaType, ratio }))).toEqual([
    { altText: "A test card in red and green.", mediaType: "image/jpeg", ratio: 4 / 3 },
    { altText: "Green hills under a pale sun.", mediaType: "image/jpeg", ratio: 3 / 4 },
  ]);
  const before = downloaded.length;
  for (const image of images) {
    expect(await settled(readerApi, image)).toMatchObject({ kind: "shown", hintsFit: true });
  }
  // What the provider served, after the reader verified it, is the copy,
  // byte for byte: no EXIF block, no location.
  const served = downloaded.slice(before);
  expect(served.map((bytes) => Buffer.from(bytes))).toEqual(
    author.written.map((bytes) => Buffer.from(bytes)),
  );
  for (const bytes of served) expect(hasApp1(bytes)).toBe(false);
});

it("gives a post still on its way up before signing out, so the hub keeps no manifest of it", async () => {
  // Every hub request and its answer, and a connection lost once, on the
  // way to the post's publication.
  const log: { method: string; path: string; status: number }[] = [];
  let lose = true;
  globals.fetch = async (input: string, init: RequestInit) => {
    const method = (init.method ?? "GET").toUpperCase();
    const path = new URL(input).pathname;
    if (lose && method === "PUT" && path.startsWith("/posts/")) {
      lose = false;
      log.push({ method, path, status: 0 });
      throw new TypeError("connection reset");
    }
    const answer = await nodeFetch(input, init);
    log.push({ method, path, status: answer.status });
    return answer;
  };
  try {
    const author = await newAccount([{ name: "ridge.png", blob: new Blob([RIDGE]) }]);
    const kit = author.api.photos;
    if (kit === undefined) throw new Error("no photo kit");
    const { draft } = storesFor(author.api);
    await draft.addPhotos(await kit.pick());
    expect(await draft.publish(null)).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      publishing: { kind: "waiting", reason: "network" },
      pending: "signed",
    });
    const registered = log.find(
      (entry) => entry.method === "PUT" && entry.path.startsWith("/media/manifests/"),
    );
    expect(registered?.status).toBeGreaterThanOrEqual(200);
    expect(registered?.status).toBeLessThan(300);

    // The sign-out, as the account screen runs it.
    await author.session.signOut(async () => {
      const gate = await draft.beforeSignOut();
      return gate.ok ? null : gate.problem;
    });
    expect(author.session.getState().status).toBe("signed_out");

    const at = (test: (entry: (typeof log)[number]) => boolean) => log.findIndex(test);
    const deletion = at((entry) => entry.method === "DELETE" && entry.path === registered?.path);
    const signOut = at((entry) => entry.method === "POST" && entry.path.endsWith("/sign-outs"));
    expect(deletion).toBeGreaterThan(-1);
    expect(log[deletion]?.status).toBeGreaterThanOrEqual(200);
    expect(log[deletion]?.status).toBeLessThan(300);
    expect(signOut).toBeGreaterThan(deletion);
    // Nothing registered or published the post again after the deletion.
    expect(
      log
        .slice(deletion + 1)
        .filter((entry) => entry.method === "PUT")
        .map((entry) => entry.path),
    ).toEqual([]);
  } finally {
    globals.fetch = nodeFetch;
  }
});

it("signs out anyway while a copy of a post may still arrive, and leaves the post to the hub", async () => {
  // The post's request leaves the device and is held on the way.
  let held: { input: string; init: RequestInit } | null = null;
  globals.fetch = async (input: string, init: RequestInit) => {
    const method = (init.method ?? "GET").toUpperCase();
    if (held === null && method === "PUT" && new URL(input).pathname.startsWith("/posts/")) {
      held = { input, init };
      throw new TypeError("connection reset");
    }
    return nodeFetch(input, init);
  };
  try {
    const author = await newAccount();
    const { draft } = storesFor(author.api);
    draft.setText("Sent, and held on the way.");
    expect(await draft.publish(null)).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      publishing: { kind: "waiting" },
      pending: "signed",
    });

    // The hub has no such post yet, so a copy may still arrive: the
    // sign-out stops and says how long to wait.
    const signOut = (withdraw: boolean) =>
      author.session.signOut(async () => {
        const gate = await draft.beforeSignOut(withdraw);
        return gate.ok ? null : gate.problem;
      });
    await signOut(true);
    const stopped = author.session.getState();
    expect(stopped.status).toBe("signed_in");
    expect(stopped.status === "signed_in" && stopped.problem?.kind).toBe("post_settling");

    // Sign out anyway.
    await signOut(false);
    expect(author.session.getState().status).toBe("signed_out");

    // The copy on its way arrives after the sign-out: the hub no longer
    // takes the revoked key's post, and serves none. A copy that reached
    // the hub before the sign-out could still be published.
    const request = held as { input: string; init: RequestInit } | null;
    if (request === null) throw new Error("no post was sent");
    const late = await nodeFetch(request.input, request.init);
    expect(late.status).toBe(401);
    expect(await late.json()).toMatchObject({ code: "wrong_signer" });
    const served = await nodeFetch(request.input, { method: "GET" });
    expect(served.status).toBe(404);
    expect(await served.json()).toMatchObject({ code: "post_not_found" });
  } finally {
    globals.fetch = nodeFetch;
  }
});
