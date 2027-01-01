// Where a post's images are kept: the session verifies the provider's entry
// in the hub's key directory with the viewer state that verified the post,
// whichever pages the person read before and whether the post is the
// account's own or another's. A feed or a list without posts brings no hub
// key certificate, so a state that read only such pages verifies no entry.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import {
  type DownloadResult,
  loadCrypto,
  type ViewerState,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import recordings from "@whitespace/crypto/test-recordings-fixture";
import type { ImageDecoder, PostImage } from "../images/read";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { ImageGate } from "../state/images";
import { fakeHub, problem } from "../testing/fakeHub";
import { environmentFor, newDevice, startedController } from "../testing/session";
import {
  AUTHOR,
  AUTHOR_ROOT_KEY,
  HUB_ROOT_KEY,
  IMAGE_POST_ID,
  PROVIDER_ADDRESSES,
  PROVIDER_ENTRY,
  PROVIDER_ID,
  ROOT_KEY_STATEMENT,
  SIGNED_AT,
  signedPage,
} from "../testing/signedPosts";

jest.mock("../members/offered", () => ({ VOICES_OFFERED: true }));

/** An account other than the fixture's author, with no posts. */
const OTHER = "c".repeat(32);

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

/** A JPEG up to its frame header, which states 16 by 20 pixels. */
const JPEG = Uint8Array.from([0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 20, 0, 16, 1, 1, 0x11, 0]);

/** The addresses the download hands the gate. The session's hub is `https://hub.example`. */
let served: readonly string[] = PROVIDER_ADDRESSES;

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
const downloadImage: typeof core.downloadImage = async ({ addresses, signal, gate }) => {
  const found = await addresses(PROVIDER_ID, signal);
  if (found === "unverified") {
    return {
      ok: false,
      reason: "not_served",
      attempts: [{ address: PROVIDER_ID, outcome: "unverified_entry", status: null }],
    } satisfies DownloadResult;
  }
  expect(found).toEqual(PROVIDER_ADDRESSES);
  await gate?.(PROVIDER_ID, served, signal);
  return { ok: true, bytes: JPEG, mediaType: "image/jpeg" };
};

/**
 * A signed-in device whose account is `own`. When that is the fixture's
 * author, the device holds the author's root key first hand, as the device
 * that made the account does: its stored viewer state pins it. The hub
 * serves the author's image post on the author's list, an empty feed, and
 * an empty list for any other account.
 */
async function signedIn(
  own: string,
  replaced: Partial<typeof core> = {},
  fetchOf: (hub: ReturnType<typeof fakeHub>) => FetchFunction = (hub) => hub.fetch,
  drawsAvif?: () => Promise<boolean>,
) {
  const device = newDevice();
  const hub = fakeHub(crypto, SIGNED_AT, { accounts: [own] });
  hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
  hub.providers.set(PROVIDER_ID, PROVIDER_ENTRY);
  hub.pages.set(AUTHOR, signedPage({ entries: ["image"] }));
  const environment = environmentFor(
    device,
    { fetch: fetchOf(hub), hubRootKey: HUB_ROOT_KEY },
    {
      now: () => SIGNED_AT * 1000,
      loadCore: async () => ({ ...core, downloadImage, ...replaced }),
    },
  );
  if (environment.kind !== "available") throw new Error("the environment is unavailable");
  const controller = await startedController({
    ...environment,
    decodeImage,
    ...(drawsAvif !== undefined && { drawsAvif }),
  });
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

const open: ImageGate = async () => () => {};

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
});

describe("an image of another account's post", () => {
  it("shows after the own empty list", async () => {
    const { api } = await signedIn(OTHER);
    expect(await api.readPosts(null)).toMatchObject({ ok: true, value: { posts: [] } });
    const image = firstImage(await api.readPostsOf(AUTHOR, null));
    expect(await shown(api, image)).toMatchObject(SHOWN);
  });
});

it("says of an image that a reversal left off the platform that it was taken down", async () => {
  const { hub, api } = await signedIn(OTHER);
  const page = signedPage({ entries: ["image"] });
  const image = firstImage(await api.readPostsOf(AUTHOR, null));
  expect(image.removed).toBe(false);
  const posts = page.posts.map((post) => ({ ...post, delisted: [image.original] }));
  hub.pages.set(AUTHOR, { ...page, posts });
  const gone = firstImage(await api.readPostsOf(AUTHOR, null));
  expect(await shown(api, gone)).toEqual({ kind: "failed", failure: "removed" });
});

it.each([
  ["", undefined, 1, [240, 120]],
  [" as AVIF where the device draws it", true, 4, [240, 120]],
  [" but no AVIF where the device cannot draw it", false, 4, []],
])(
  "gives a photo the smaller versions the hub signed%s, and none for an answer that does not decode",
  async (_, draws, mediaType, expected) => {
    const { verifyImageVersions } = core.ViewerState.prototype;
    const verify = jest.spyOn(core.ViewerState.prototype, "verifyImageVersions");
    verify.mockImplementation(function (this: ViewerState, ...given) {
      return verifyImageVersions.apply(this, given).map((one) => ({ ...one, mediaType }));
    });
    const drawsAvif = draws === undefined ? undefined : async () => draws;
    const { hub, api } = await signedIn(OTHER, {}, undefined, drawsAvif);
    const page = signedPage();
    const { post } = recordings;
    const b64 = (hex: string) => core.toBase64Url(core.fromHex(hex));
    const view = {
      post: b64(post.post),
      post_id: post.post_id,
      publication: b64(post.record),
      manifest: b64(post.manifest),
      display_hints: [],
      delisted: [],
    };
    const answers = [[b64(recordings.of_poster)], ["!"]];
    const posts = answers.map((image_versions) => ({ ...view, image_versions }));
    const directory = { ...page.directory, key_standings: [b64(post.standing)] };
    hub.pages.set(AUTHOR, { ...page, posts, directory });
    const read = await api.readPostsOf(AUTHOR, null);
    if (!read.ok) throw new Error(read.problem.kind);
    const widths = read.value.posts.map((one) => {
      const part = one.kind === "text" ? one.parts.find(({ kind }) => kind === "recording") : null;
      const picture = part?.kind === "recording" ? part.recording.picture : null;
      return typeof picture === "string" ? null : picture?.versions?.map(({ width }) => width);
    });
    verify.mockRestore();
    expect(widths).toEqual([expected, []]);
  },
);

it("plays a draft of a part after another read of it, and says of a draft whether it could check that", async () => {
  const stored = new Map(
    recordings.objects.map((hex) => [crypto.contentIdText(core.fromHex(hex)), core.fromHex(hex)]),
  );
  const { hub, api } = await signedIn(OTHER, {
    downloadImage: async ({ image }) => {
      const bytes = stored.get(image.original);
      if (bytes === undefined) throw new Error(`nothing stored for ${image.original}`);
      return { ok: true, bytes, mediaType: null, provider: PROVIDER_ID };
    },
  });
  const { post, derivations } = recordings;
  const b64 = (hex: string) => core.toBase64Url(core.fromHex(hex));
  const { hub_key_certificates } = signedPage().directory;
  const page = await (async () => {
    const view = { post: b64(post.post), post_id: post.post_id, publication: b64(post.record) };
    const shown = { ...view, manifest: b64(post.manifest), display_hints: [], delisted: [] };
    const directory = { hub_key_certificates, key_standings: [b64(post.standing)] };
    hub.pages.set(AUTHOR, { ...signedPage(), posts: [shown], directory });
    return api.readPostsOf(AUTHOR, null);
  })();
  const [published] = page.ok ? page.value.posts : [];
  const originals = (published?.kind === "text" ? published.parts : []).flatMap((part) =>
    part.kind === "recording" ? [part.recording] : [],
  );
  const poster = originals[0]?.picture;
  const id = "1f".repeat(16);
  /** What the hub answers next, with the derivation of the first video as `first`. */
  const answer = (
    first: string | undefined = derivations[0],
    delisted: readonly string[] = [],
    locations: readonly { provider_id: string }[] = [],
  ) =>
    hub.queue("GET /collaborations/requests/{account}/drafts/{post_id}", {
      status: 200,
      body: {
        ...{ post: b64(post.post), story: null, mention: null, submitted_at: SIGNED_AT },
        ...{ manifest: b64(post.manifest), manifest_received_at: SIGNED_AT, delisted },
        derivations: [first, derivations[1], derivations[2]].map((derivation, at) => ({
          source: originals[at]?.original,
          derivation: b64(derivation ?? ""),
          ...{ locations, delisted: [], lost: [] },
        })),
        directory: { hub_key_certificates, key_standings: [b64(post.standing)] },
      },
    });
  const reads = { request: id, draft: post.post_id, author: AUTHOR };
  const read = async (organisation: string | null = null) => {
    const draft = await api.collaborations.of(organisation).readDraft(reads);
    if (!draft.ok || draft.value.kind !== "text") throw new Error("the draft does not verify");
    return draft.value;
  };
  answer();
  const draft = await read();
  expect(draft.playable).toBe(true);
  // What the next draft can name without an upload, and at which provider.
  const [film] = draft.held?.blocks ?? [];
  expect(film?.recordingOriginal).toBe(originals[0]?.original);
  expect(film?.recordingSize).toBeGreaterThan(0);
  expect(draft.held?.provider).toBe(poster && typeof poster === "object" && poster.locations[0]);
  // A sound may have no picture, and an organisation's uploads count for all of its editors.
  answer(undefined, [], [{ provider_id: "e".repeat(64) }]);
  expect((await read(OTHER)).held).toMatchObject({ provider: "e".repeat(64), signer: OTHER });
  const video = draft.parts.find((part) => part.kind === "recording")?.recording;
  const open = video?.open;
  if (typeof open !== "object" || !("read" in open)) throw new Error("nothing opens the video");
  const way = { gate: open, isRelayed: () => false, relayIsOff: () => {}, notRelayed: () => {} };
  const play = () => open.read(new AbortController().signal, way as never);
  answer();
  expect(await play()).toMatchObject({ kind: "ready" });
  hub.queue(
    "GET /collaborations/requests/{account}/drafts/{post_id}",
    problem(404, "draft_not_found"),
  );
  expect(await play()).toEqual({ kind: "failed", failure: "removed" });
  // What the hub signed for another original of the draft.
  answer(derivations[1]);
  expect(await play()).toEqual({ kind: "failed", failure: "altered" });

  answer(derivations[1]);
  const unchecked = await read();
  expect(unchecked.playable).toBe(false);
  expect(unchecked.parts.map(({ kind }) => kind)).toEqual(draft.parts.map(({ kind }) => kind));
  if (poster === null || typeof poster !== "object") throw new Error("the video has no poster");
  answer(derivations[0], [poster.original]);
  expect((await read()).parts[0]).toEqual({ kind: "unsupported" });
});

it("reads the picture of a page unsigned, one that only members see signed, and none that the hub refuses", async () => {
  const { hub, api } = await signedIn(OTHER);
  const id = `01${"ab".repeat(32)}`;
  const { signal } = new AbortController();
  const route = "{account}/{post_id}";
  const file = { status: 200, body: "" };
  hub.queue(`GET /media/pictures/${route}`, file);
  hub.queue(`GET /media/member-pictures/${route}`, file);
  const picture = { page: AUTHOR, id };
  expect(await api.readPicture(picture, signal)).toMatchObject({ uri: "memory:decoded" });
  expect(await api.readPicture({ ...picture, member: true }, signal)).not.toBeNull();
  expect(await api.readPicture(picture, signal)).toBeNull();
  expect(hub.requests.filter(({ path }) => path.startsWith("/media/"))).toEqual([
    { method: "GET", path: `/media/pictures/${AUTHOR}/${id}`, signed: false },
    { method: "GET", path: `/media/member-pictures/${AUTHOR}/${id}`, signed: true },
    { method: "GET", path: `/media/pictures/${AUTHOR}/${id}`, signed: false },
  ]);
});

it.each([
  ["the hub's own storage", ["https://hub.example/hosted-storage"], false],
  ["a name below the hub's", ["https://node.hub.example"], true],
  ["a node that also names the hub", ["https://hub.example", "https://node.example"], true],
])(
  "tells the image store whether a photo lies on somebody's own computer: %s",
  async (_, at, node) => {
    served = at;
    const { api } = await signedIn(OTHER);
    const image = firstImage(await api.readPostsOf(AUTHOR, null));
    expect(image.account).toBe(AUTHOR);
    const stored = { ...image, locations: [PROVIDER_ID] };
    const sealed: PostImage = {
      ...stored,
      open: (options) => downloadImage({ ...options, crypto, image: stored }),
    };
    // The photo of a post and that of a private message.
    for (const one of [stored, sealed]) {
      const gate = jest.fn(open);
      expect(await api.readImage(one, new AbortController().signal, gate)).toMatchObject(SHOWN);
      expect(gate.mock.calls).toEqual([[PROVIDER_ID, node, expect.anything()]]);
    }
  },
);

/** One run of a picture story without words or a mention. */
const pictureRun = (): Parameters<AccountApi["publishImageStory"]>[0] => ({
  photo: {
    contentId: core.toHex(crypto.contentId(JPEG)),
    size: JPEG.length,
    mediaType: "image/jpeg",
    aspect: 4,
    width: 9,
    height: 16,
    blob: new Blob([JPEG]),
    uri: "memory:copy",
    release: () => {},
  },
  altText: "",
  words: { place: "middle", text: "" },
  language: null,
  paidPartnership: false,
  mention: null,
  organisation: null,
  part: null,
  partnership: null,
  project: null,
  resumable: null,
  signal: new AbortController().signal,
  onProgress: () => {},
});

it("signs the words over a story's picture as constructed, none for blank ones, and refuses wrong ones before anything is sent", async () => {
  const publishImageStory = jest.fn(
    async (_: core.ImageStoryOptions): Promise<core.MediaStoryResult> => ({
      kind: "published",
      storyId: "s1",
      publication: new Uint8Array(),
    }),
  );
  const { api } = await signedIn(OTHER, { publishImageStory });
  const publish = (text: string) =>
    api.publishImageStory({ ...pictureRun(), words: { place: "top", text } });
  await publish(" Up here. ");
  await publish("  ");
  expect(await publish("a".repeat(121))).toMatchObject({
    kind: "refused",
    problem: { kind: "story_words", code: "too_long" },
  });
  expect(publishImageStory.mock.calls.map(([options]) => options.words)).toEqual([
    { place: "top", text: "Up here." },
    undefined,
  ]);
});

it("mentions in a picture story whom the person chose, and nobody otherwise", async () => {
  const publishImageStory = jest.fn(
    async (_: core.ImageStoryOptions): Promise<core.MediaStoryResult> => ({
      kind: "published",
      storyId: "s1",
      publication: new Uint8Array(),
    }),
  );
  const { api } = await signedIn(OTHER, { publishImageStory });
  for (const mention of [AUTHOR, null]) await api.publishImageStory({ ...pictureRun(), mention });
  expect(publishImageStory.mock.calls.map(([options]) => options.mention)).toEqual([
    AUTHOR,
    undefined,
  ]);
});

it("gives a story its signed label or the hub's mark, and says that another is of an unknown kind, not that it failed", async () => {
  const kept = {
    story: {
      storyIdText: "s1",
      accountText: AUTHOR,
      content: { kind: "text", text: "Morning." },
      words: null,
      mentioned: null,
      language: "en",
      paidPartnership: true,
      publishedAt: SIGNED_AT,
      expiresAt: SIGNED_AT + 86400,
    },
    displayHints: null,
  };
  const words = { place: "top", text: "Up here." };
  const content = {
    kind: "image",
    imageOriginal: "c1",
    imageSize: 1,
    imageMediaType: "image/jpeg",
    imageLocations: [],
    aspectRatio: 4,
    altText: null,
  };
  const laid = {
    ...kept,
    markedAsAd: true,
    story: {
      ...kept.story,
      storyIdText: "s0",
      content,
      words,
      mentioned: OTHER,
      paidPartnership: false,
    },
  };
  const paidBy = "b".repeat(32);
  const list = {
    ok: true,
    stories: [
      { ...kept, paidBy },
      { ...laid, paidBy },
    ],
    failed: 0,
    delisted: 1,
    unsupported: ["s2"],
  };
  const readAccountStories = async () => list as unknown as core.StoryList;
  const readProjectStories = readAccountStories;
  const { api, hub } = await signedIn(OTHER, { readAccountStories, readProjectStories });
  const payer = { id: paidBy, name: "Studio North" };
  hub.queue("GET /organisations/{account}/page", {
    status: 200,
    body: { ...payer, website: "https://north.example" },
  });
  const read = await api.readStories(AUTHOR, new AbortController().signal);
  // The hub cannot put a name on a story that its author did not label.
  expect(read.ok && read.value.stories.map((story) => story.paidBy)).toEqual([undefined, payer]);
  expect(read).toMatchObject({
    ok: true,
    value: {
      stories: [
        { id: "s0", content: { kind: "image", words }, mentioned: OTHER, markedAsAd: true },
        { id: "s1", paidPartnership: true, mentioned: null },
      ],
      failed: false,
      unsupported: ["s2"],
    },
  });

  // Only a member's reads of the pictures are signed.
  for (const member of [true, false]) {
    const shown = await api.readProjectStories(paidBy, member, new AbortController().signal);
    const image = { shownBy: { id: "s0", inProject: member } };
    expect(shown).toMatchObject({ value: { stories: [{ content: { image } }, {}] } });
  }
  hub.queue("DELETE /stories/s0/pages/{account}", problem(404, "page_not_found"));
  expect(await api.takeStoryOff("s0", paidBy, null)).toEqual({
    ok: false,
    problem: { kind: "story_not_taken_off" },
  });
});

describe("a photo through the hub's relay", () => {
  const PUBLIC = `/media/relay/${IMAGE_POST_ID}/v1/objects/`;
  const MEMBERS = `/media/relay-for-members/${IMAGE_POST_ID}/v1/objects/`;
  const refusal = (status: number, code: string) =>
    new Response(JSON.stringify({ type: "about:blank", title: code, status, code }), {
      status,
      headers: { "content-type": "application/problem+json" },
    });

  /**
   * What the relay read of the fixture's photo gives and what it sent, at a
   * hub that answers the unsigned path with `open` and the signed one with
   * the photo.
   */
  async function relayed(open: () => Response, inProject = false) {
    const sent: { path: string; signed: boolean }[] = [];
    const { api } = await signedIn(
      OTHER,
      { downloadImage: core.downloadImage },
      (hub) => async (input, init) => {
        const { pathname } = new URL(input);
        if (!pathname.startsWith("/media/relay")) return hub.fetch(input, init);
        const signed = new Headers(init.headers).has("Whitespace-Signature");
        sent.push({ path: pathname, signed });
        return signed ? new Response(JPEG) : open();
      },
    );
    const image = firstImage(await api.readPostsOf(AUTHOR, null));
    const original = crypto.contentIdText(JPEG);
    const { shownBy } = image;
    if (shownBy === null) throw new Error("no post shows it");
    const read = await api.relayImage(
      {
        ...image,
        original,
        size: JPEG.length,
        mediaType: "image/jpeg",
        shownBy: { ...shownBy, inProject },
      },
      PROVIDER_ID,
      new AbortController().signal,
    );
    const paths = sent.map(({ path, signed }) => ({ path: path.replace(original, ""), signed }));
    return { read, paths };
  }

  it("is asked by its post without saying who asks, and checked like a provider's", async () => {
    const whole = await relayed(() => new Response(JPEG));
    expect(whole).toMatchObject({ read: SHOWN, paths: [{ path: PUBLIC, signed: false }] });
    const other = await relayed(() => new Response(JPEG.toReversed()));
    expect(other.read).toEqual({ kind: "failed", failure: "altered" });
  });

  it("is asked with a signature only for a post in a project that the open path does not give", async () => {
    const missing = () => refusal(404, "not_found");
    const shown = await relayed(missing, true);
    expect(shown.read).toMatchObject(SHOWN);
    expect(shown.paths).toEqual([
      { path: PUBLIC, signed: false },
      { path: MEMBERS, signed: true },
    ]);
    const gone = await relayed(missing);
    expect(gone.read).toEqual({ kind: "failed", failure: "missing" });
    expect(gone.paths).toEqual([{ path: PUBLIC, signed: false }]);
  });

  it("tells a photo it cannot bring from one that is for people who are signed in", async () => {
    const away = await relayed(() => refusal(503, "unavailable"));
    expect(away.read).toEqual({ kind: "failed", failure: "not_relayed" });
    const closed = await relayed(() => refusal(401, "sign_in_required"));
    expect(closed.read).toEqual({ kind: "failed", failure: "signed_in_only" });
  });

  it("says that a hub has no relay", async () => {
    expect((await relayed(() => refusal(404, "relay_off"), true)).read).toBeNull();
  });
});

it("streams a video from somebody's own computer through the hub's relay, and asks about that computer only where the relay does not bring it", async () => {
  const bytes = (text: string) => new TextEncoder().encode(text);
  const files = new Map<string, Uint8Array>();
  const file = (content: Uint8Array, playlist: boolean) => {
    const contentId = crypto.contentIdText(content);
    files.set(contentId, content);
    return { contentId, size: content.length, playlist, locations: [] };
  };
  const [init, segment] = [file(bytes("init"), false), file(bytes("segment"), false)];
  const version = file(
    bytes(
      `#EXTM3U\n#EXT-X-MAP:URI="${init.contentId}"\n#EXTINF:5,\n${segment.contentId}\n#EXT-X-ENDLIST`,
    ),
    true,
  );
  const all = file(
    bytes(`#EXTM3U\n#EXT-X-STREAM-INF:CODECS="avc1",BANDWIDTH=1\n${version.contentId}`),
    true,
  );
  const content = {
    ...{ kind: "video", recordingOriginal: "v1", durationMs: 5000, width: 16, height: 20 },
    ...{ imageOriginal: null, title: null, altText: null },
  };
  const story = {
    ...{ storyIdText: "s1", accountText: AUTHOR, content, words: null, mentioned: null },
    ...{ language: "en", paidPartnership: false, publishedAt: SIGNED_AT, expiresAt: SIGNED_AT + 1 },
  };
  const playback = { objects: [init, segment, version, all], locations: [PROVIDER_ID] };
  const shown = { story, manifest: bytes("m"), displayHints: null, delisted: [], playback };
  const list = { ok: true, stories: [shown], failed: 0, delisted: 0, unsupported: [] };

  let relay: "brings" | "off" | "fails" | "gone" | "for signed-in" = "brings";
  const relayed: string[] = [];
  const direct: string[] = [];
  const refusal = (status: number, code: string) =>
    new Response(JSON.stringify({ type: "about:blank", title: code, status, code }), {
      status,
      headers: { "content-type": "application/problem+json" },
    });
  const atComputer: NonNullable<core.DownloadOptions["fetch"]> = async (input) => {
    const address = PROVIDER_ADDRESSES.find((address) => input.startsWith(address));
    if (address === undefined) throw new Error(`asked elsewhere: ${input}`);
    const id = input.split("/").at(-1) ?? "";
    direct.push(id);
    return new Response(files.get(id)?.slice());
  };
  const { api } = await signedIn(
    OTHER,
    {
      // Without a `fetch` of its own the download asks the computer itself.
      downloadImage: (options) => core.downloadImage({ fetch: atComputer, ...options }),
      readAccountStories: async () => list as unknown as core.StoryList,
    },
    (hub) => async (input, init) => {
      const { origin, pathname } = new URL(input);
      const id = pathname.split("/").at(-1) ?? "";
      if (!pathname.startsWith("/media/relay")) return hub.fetch(input, init);
      expect(origin + pathname).toBe(`https://hub.example/media/relay/s1/v1/objects/${id}`);
      expect(new Headers(init.headers).has("Whitespace-Signature")).toBe(false);
      relayed.push(id);
      if (relay === "brings") return new Response(files.get(id)?.slice());
      if (relay === "gone") return refusal(404, "not_found");
      if (relay === "for signed-in") return refusal(401, "sign_in_required");
      return relay === "off" ? refusal(404, "relay_off") : refusal(503, "unavailable");
    },
  );
  // Brings the certificate that the entry of the computer verifies with.
  await api.readPostsOf(AUTHOR, null);
  const read = await api.readStories(AUTHOR, new AbortController().signal);
  const opened = read.ok ? read.value.stories[0]?.content : undefined;
  if (opened?.kind !== "video") throw new Error("the story has no video");
  const { open } = opened.recording;
  if (typeof open === "string" || !("account" in open)) throw new Error("nothing to read");
  const { images, nodes } = storesFor(api);
  const refused = jest.fn();
  const { signal } = new AbortController();
  const play = () => open.read(signal, images.recordingWay(AUTHOR, refused));

  const streamed = await play();
  if (streamed.kind !== "ready") throw new Error(`it does not play: ${streamed.failure}`);
  expect(await streamed.load(segment, signal)).toMatchObject({ ok: true, bytes: bytes("segment") });
  expect(relayed).toEqual([all, version, segment].map(({ contentId }) => contentId));

  // What the hub refuses is offered nowhere else. The feed goes on with
  // another version where one piece is gone.
  const asks = { kind: "asks", provider: PROVIDER_ID };
  relay = "gone";
  expect(await streamed.load(segment, signal)).toMatchObject({ attempts: [{ status: 404 }] });
  expect(await play()).toEqual({ kind: "failed", failure: "missing" });
  relay = "for signed-in";
  expect(await play()).toEqual({ kind: "failed", failure: "signed_in_only" });
  expect(refused).not.toHaveBeenCalledWith(asks, true);
  relay = "fails";
  expect(await play()).toEqual({ kind: "failed", failure: "unreachable" });
  expect(refused).toHaveBeenLastCalledWith(asks, true);
  relay = "off";
  expect(await play()).toEqual({ kind: "failed", failure: "unreachable" });
  expect(refused).toHaveBeenLastCalledWith(asks);
  expect(direct).toEqual([]);

  // Nobody asks a hub again that has no relay.
  relayed.length = 0;
  await play();
  expect(images.wayOf(AUTHOR, PROVIDER_ID)).toBeNull();
  nodes.allow(AUTHOR, PROVIDER_ID, false);
  expect(await play()).toMatchObject({ kind: "ready" });
  expect(direct).toEqual([all, version].map(({ contentId }) => contentId));
  expect(relayed).toEqual([]);
});

describe("the hub's preview of a photo on somebody's own computer", () => {
  /** Whether it was shown, and what was asked, at a hub that answers each path with its status. */
  async function preview(statuses: { open: number; members: number }, inProject: boolean) {
    const sent: { path: string; signed: boolean }[] = [];
    const { api } = await signedIn(OTHER, {}, (hub) => async (input, init) => {
      const { pathname } = new URL(input);
      if (!pathname.startsWith("/media/previews")) return hub.fetch(input, init);
      const signed = new Headers(init.headers).has("Whitespace-Signature");
      sent.push({ path: pathname, signed });
      const status = signed ? statuses.members : statuses.open;
      if (status === 200) return new Response(JPEG);
      const problem = { type: "about:blank", title: "no", status, code: "not_found" };
      const headers = { "content-type": "application/problem+json" };
      return new Response(JSON.stringify(problem), { status, headers });
    });
    const image = firstImage(await api.readPostsOf(AUTHOR, null));
    const shownBy = { id: IMAGE_POST_ID, inProject };
    const read = await api.readPreview({ ...image, shownBy }, new AbortController().signal);
    return { shown: read !== null, sent, original: image.original };
  }

  it("is asked without saying who asks, and with a signature only for what a project alone shows", async () => {
    const everyone = await preview({ open: 200, members: 404 }, true);
    const open = {
      path: `/media/previews/${IMAGE_POST_ID}/${everyone.original}`,
      signed: false,
    };
    expect(everyone).toMatchObject({ shown: true, sent: [open] });
    const member = await preview({ open: 404, members: 200 }, true);
    const path = `/media/previews-for-members/${IMAGE_POST_ID}/${member.original}`;
    expect(member).toMatchObject({ shown: true, sent: [open, { path, signed: true }] });
    const gone = await preview({ open: 404, members: 200 }, false);
    expect(gone).toMatchObject({ shown: false, sent: [open] });
  });
});

// What the reads answer to who does not say so: packages/crypto/test/recovery.test.ts.
it("reads comments and stories as an app that shows who came back by mail", async () => {
  const said: unknown[] = [];
  const read = async ({ cameBack }: { readonly cameBack?: "shown" }) => {
    said.push(cameBack);
    throw new Error("no hub");
  };
  const { api } = await signedIn(OTHER, {
    ...{ readPostComments: read, readHiddenComments: read },
    ...{ readAccountStories: read, readProjectStories: read },
  });
  const { signal } = new AbortController();
  await api.readComments("01".repeat(33), null, signal);
  await api.readHiddenComments("01".repeat(33), null, signal);
  await api.readStories(AUTHOR, signal);
  await api.readProjectStories(OTHER, true, signal);
  expect(said).toEqual(["shown", "shown", "shown", "shown"]);
});
