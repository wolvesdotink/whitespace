// Where a post's images are kept: the session verifies the provider's entry
// in the hub's key directory with the viewer state that verified the post,
// whichever pages the person read before and whether the post is the
// account's own or another's. A feed or a list without posts brings no hub
// key certificate, so a state that read only such pages verifies no entry.

import * as core from "@whitespace/crypto";
import { type DownloadResult, loadCrypto, type WhitespaceCrypto } from "@whitespace/crypto";
import type { ImageDecoder, PostImage } from "../images/read";
import type { AccountApi } from "../session/controller";
import { fakeHub } from "../testing/fakeHub";
import { environmentFor, newDevice, startedController } from "../testing/session";
import {
  AUTHOR,
  AUTHOR_ROOT_KEY,
  HUB_ROOT_KEY,
  PROVIDER_ADDRESSES,
  PROVIDER_ENTRY,
  PROVIDER_ID,
  ROOT_KEY_STATEMENT,
  SIGNED_AT,
  signedPage,
} from "../testing/signedPosts";

/** An account other than the fixture's author, with no posts. */
const OTHER = "c".repeat(32);

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

/** A JPEG up to its frame header, which states 16 by 20 pixels. */
const JPEG = Uint8Array.from([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 20, 0, 16, 1, 1, 0x11, 0]);

const decodeImage: ImageDecoder = async (bytes) => ({
  uri: "memory:decoded",
  width: 16,
  height: 20,
  bytes: bytes.length,
  release: () => {},
});

/**
 * The client core's download, with the fixture's provider in place of the
 * locations of the fixture's manifest, which names none. It asks the lookup
 * the session hands it where that provider is kept, and serves the image
 * once the answer is the provider's verified addresses.
 */
const downloadImage: typeof core.downloadImage = async ({ addresses, signal }) => {
  const found = await addresses(PROVIDER_ID, signal);
  if (found === "unverified") {
    return {
      ok: false,
      reason: "not_served",
      attempts: [{ address: PROVIDER_ID, outcome: "unverified_entry", status: null }],
    } satisfies DownloadResult;
  }
  expect(found).toEqual(PROVIDER_ADDRESSES);
  return { ok: true, bytes: JPEG, mediaType: "image/jpeg" };
};

/**
 * A signed-in device whose account is `own`. When that is the fixture's
 * author, the device holds the author's root key first hand, as the device
 * that made the account does: its stored viewer state pins it. The hub
 * serves the author's image post on the author's list, an empty feed, and
 * an empty list for any other account.
 */
async function signedIn(own: string, replaced: Partial<typeof core> = {}) {
  const device = newDevice();
  const hub = fakeHub(crypto, SIGNED_AT, { accounts: [own] });
  hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
  hub.providers.set(PROVIDER_ID, PROVIDER_ENTRY);
  hub.pages.set(AUTHOR, signedPage({ entries: ["image"] }));
  const environment = environmentFor(
    device,
    { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
    {
      now: () => SIGNED_AT * 1000,
      loadCore: async () => ({ ...core, downloadImage, ...replaced }),
    },
  );
  if (environment.kind !== "available") throw new Error("the environment is unavailable");
  const controller = await startedController({ ...environment, decodeImage });
  await controller.create();
  if (own === AUTHOR) {
    const viewer = crypto.createViewerState(HUB_ROOT_KEY, () => core.unixSeconds(SIGNED_AT));
    viewer.pinOwnRootKey(core.fromHex(AUTHOR), AUTHOR_ROOT_KEY);
    await core.saveViewerState(device.store, viewer);
    viewer.dispose();
  }
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
  return { hub, api: state.api };
}

/** The first image of the first post of a page the API read. */
function firstImage(read: Awaited<ReturnType<AccountApi["readPosts"]>>): PostImage {
  if (!read.ok) throw new Error(`the read failed: ${read.problem.kind}`);
  const [post] = read.value.posts;
  if (post?.kind !== "text") throw new Error(`expected a verified post, got ${post?.kind}`);
  for (const part of post.parts) if (part.kind === "image") return part.image;
  throw new Error("the post has no image");
}

const open = async () => () => {};

/**
 * What reading `image` gives, as the image store asks for it. The fixture's
 * manifest names no provider, and an image that names none is not fetched,
 * so the image names the fixture's provider here, as the download does.
 */
const shown = (api: AccountApi, image: PostImage) =>
  api.readImage({ ...image, locations: [PROVIDER_ID] }, new AbortController().signal, open);

const SHOWN = { kind: "shown", image: expect.objectContaining({ width: 16, height: 20 }) };

describe("an image of the own post", () => {
  it("shows after an empty feed", async () => {
    const { hub, api } = await signedIn(AUTHOR);
    expect(await api.readFeed(null)).toMatchObject({ ok: true, value: { posts: [] } });
    const image = firstImage(await api.readPosts(null));
    expect(await shown(api, image)).toMatchObject(SHOWN);
    expect(hub.requests.filter((r) => r.path.startsWith("/directory/providers/"))).toEqual([
      { method: "GET", path: `/directory/providers/${PROVIDER_ID}`, signed: false },
    ]);
  });

  it("shows after another account's empty list", async () => {
    const { api } = await signedIn(AUTHOR);
    expect(await api.readPostsOf(OTHER, null)).toMatchObject({ ok: true, value: { posts: [] } });
    expect(await shown(api, firstImage(await api.readPosts(null)))).toMatchObject(SHOWN);
  });
});

describe("an image of another account's post", () => {
  it("shows after the own empty list", async () => {
    const { api } = await signedIn(OTHER);
    expect(await api.readPosts(null)).toMatchObject({ ok: true, value: { posts: [] } });
    const image = firstImage(await api.readPostsOf(AUTHOR, null));
    expect(await shown(api, image)).toMatchObject(SHOWN);
  });
});

it("leaves out a delisted story and one of an unknown kind, and counts neither as failed", async () => {
  const kept = {
    story: {
      storyIdText: "s1",
      accountText: AUTHOR,
      content: { kind: "text", text: "Morning." },
      language: "en",
      publishedAt: SIGNED_AT,
      expiresAt: SIGNED_AT + 86400,
    },
    displayHints: null,
  };
  const newer = {
    ...kept,
    story: { ...kept.story, storyIdText: "s2", content: { kind: "video" } },
  };
  const readAccountStories = async () =>
    ({ ok: true, stories: [newer, kept], failed: 0, delisted: 1 }) as unknown as core.StoryList;
  const { api } = await signedIn(OTHER, { readAccountStories });
  expect(await api.readStories(AUTHOR, new AbortController().signal)).toMatchObject({
    ok: true,
    value: { stories: [{ id: "s1" }], failed: false },
  });
});
