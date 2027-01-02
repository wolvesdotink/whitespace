// What the session's account API makes of the hub's answers about posts
// and profiles: each post verified against its author's root key, the own
// key never taken from the hub, profiles checked against what was asked,
// and a malformed answer turned into a problem. The hub in memory serves
// posts signed from test seeds, as they are or changed, so it can lie.

import * as core from "@whitespace/crypto";
import { loadCrypto, type PostBlock, ViewerState, type WhitespaceCrypto } from "@whitespace/crypto";
import { readReportsPage } from "../reports/reports";
import {
  type AccountApi,
  type CommentsFrom,
  OWN_COMMENTS_PAGES,
  type PostPlaces,
  type SessionState,
} from "../session/controller";
import { bylinesOf, storesFor } from "../state/accountStores";
import { readStatementsPage } from "../statements/read";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import { ON_PROFILE } from "../testing/publish";
import {
  type EnvironmentExtras,
  environmentFor,
  newDevice,
  startedController,
} from "../testing/session";
import {
  AUTHOR,
  CAME_BACK,
  HUB_ROOT_KEY,
  IMAGE_ALT,
  IMAGE_POST_ID,
  IMAGE_TEXT,
  REVOKED_POST_ID,
  ROOT_KEY_STATEMENT,
  rootKeyChange,
  SIGNED_AT,
  SUCCESSOR_STATEMENT,
  signedPage,
  TEXT,
} from "../testing/signedPosts";
import type { Topic } from "../topics/topics";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));

const B = "b".repeat(32);
const C = "c".repeat(32);
/** Twenty accounts, as many as a page has authors. */
const AUTHORS = Array.from({ length: 20 }, (_, i) => (i + 16).toString(16).repeat(16));
const EMPTY = { key_standings: [], hub_key_certificates: [] };

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

/**
 * A signed-in device on a hub whose answers are signed under the fixture's
 * hub root key, at the time the fixture was signed for. `own` is the
 * account id the hub hands this device.
 */
async function signedIn({
  own,
  fetch,
  loadCore,
}: {
  own?: string;
  fetch?: (hub: FakeHub) => FakeHub["fetch"];
  loadCore?: EnvironmentExtras["loadCore"];
} = {}) {
  const hub = fakeHub(crypto, SIGNED_AT, { accounts: own === undefined ? [] : [own] });
  const controller = await startedController(
    environmentFor(
      newDevice(),
      { fetch: fetch?.(hub) ?? hub.fetch, hubRootKey: HUB_ROOT_KEY },
      { now: () => SIGNED_AT * 1000, ...(loadCore !== undefined && { loadCore }) },
    ),
  );
  await controller.create();
  const state: SessionState = controller.getState();
  if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
  return { hub, controller, api: state.api };
}

/** A block as the client core gives one it cannot show. */
const NO_BLOCK: PostBlock = {
  kind: "unsupported",
  typeCode: 0,
  text: null,
  imageOriginal: null,
  aspectRatio: null,
  altText: null,
  imageSize: null,
  imageMediaType: null,
  imageLocations: [],
  recordingOriginal: null,
  recordingSize: null,
  durationMs: null,
  width: null,
  height: null,
  title: null,
};

const some = (block: PostBlock | undefined) => (block === undefined ? [] : [block]);

afterEach(() => jest.restoreAllMocks());

const rootKeyRequests = (hub: FakeHub, account: string) =>
  hub.requests.filter((r) => r.path === `/directory/accounts/${account}/root-key`).length;

describe("posts of other accounts", () => {
  it("verify against the author's root key, which the hub states once per session", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    hub.pages.set(AUTHOR, signedPage());
    const feed = await api.readFeed(null);
    expect(feed).toMatchObject({
      ok: true,
      value: {
        posts: [{ kind: "text", author: AUTHOR, parts: [{ kind: "text", text: TEXT }] }],
        nextCursor: null,
      },
    });
    expect(await api.readPostsOf(AUTHOR, null)).toEqual(feed);
    expect(rootKeyRequests(hub, AUTHOR)).toBe(1);
  });

  it("verify as highlights too, and say that they are some", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, ...page } = signedPage();
    hub.pages.set("highlights", {
      ...page,
      posts: posts.map((post) => ({ ...post, highlight: true })),
    });
    const value = [{ kind: "text", author: AUTHOR, highlight: true }];
    expect(await api.readHighlights(AUTHOR)).toMatchObject({ ok: true, value });
  });

  it("verify after the author replaced the root key that certified the device", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, SUCCESSOR_STATEMENT);
    hub.rootKeyChanges.set(AUTHOR, [rootKeyChange(crypto)]);
    hub.pages.set("feed", signedPage());
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text", author: AUTHOR }] },
    });
  });

  it("verify again with the changes that the browser's cache did not hold yet", async () => {
    const { hub, api } = await signedIn({
      fetch: (hub) => async (input, init) => {
        const cached = String(input).endsWith("/root-key") && init.cache !== "reload";
        return cached
          ? Response.json({ statement: SUCCESSOR_STATEMENT, changes: [] })
          : hub.fetch(input, init);
      },
    });
    hub.rootKeys.set(AUTHOR, SUCCESSOR_STATEMENT);
    hub.rootKeyChanges.set(AUTHOR, [rootKeyChange(crypto)]);
    hub.pages.set("feed", signedPage());
    const verified = { ok: true, value: { posts: [{ kind: "text", author: AUTHOR }] } };
    expect(await api.readFeed(null)).toMatchObject(verified);
  });

  it("carry the day on which the author came back by mail, as does their page", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, SUCCESSOR_STATEMENT);
    hub.rootKeyChanges.set(AUTHOR, [CAME_BACK.change]);
    const marked = [{ kind: "text", author: AUTHOR, cameBackAt: CAME_BACK.at }];
    for (const page of [CAME_BACK.before(), CAME_BACK.after()]) {
      hub.pages.set("feed", page);
      expect(await api.readFeed(null)).toMatchObject({ ok: true, value: { posts: marked } });
    }
    expect(await api.readCameBack(AUTHOR)).toBe(CAME_BACK.at);
  });

  it("carry that day on a draft too, which the author sends for a request to work together", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, SUCCESSOR_STATEMENT);
    hub.rootKeyChanges.set(AUTHOR, [CAME_BACK.change]);
    const { posts, directory } = CAME_BACK.after();
    hub.pages.set("feed", CAME_BACK.after());
    // Reading it takes the new root key.
    const marked = { posts: [{ kind: "text", cameBackAt: CAME_BACK.at }] };
    expect(await api.readFeed(null)).toMatchObject({ ok: true, value: marked });
    const { post, post_id: draft } = posts[0] ?? {};
    hub.queue("GET /collaborations/requests/{account}/drafts/{post_id}", {
      status: 200,
      body: { post, submitted_at: SIGNED_AT, directory, delisted: [], derivations: [] },
    });
    const read = { request: "1f".repeat(16), draft: draft ?? "", author: AUTHOR };
    expect(await api.collaborations.of(null).readDraft(read)).toMatchObject({
      ok: true,
      value: { kind: "text", cameBackAt: CAME_BACK.at },
    });
  });

  it("take no other post for the one that was asked for", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, directory } = signedPage();
    hub.queue("GET /posts/{post_id}", { status: 200, body: { ...posts[0], directory } });
    expect(await api.readPost(IMAGE_POST_ID, new AbortController().signal)).toEqual({
      ok: true,
      value: { id: IMAGE_POST_ID, kind: "unverified" },
    });
  });

  it("are read as a member only once the hub serves everybody no such post", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, directory } = signedPage();
    const [post] = posts;
    if (post === undefined) throw new Error("no post");
    const { signal } = new AbortController();
    const inProject = () => hub.requests.filter(({ path }) => path.endsWith("/in-project"));
    const page = { comments: [], directory, next_cursor: null };
    hub.queue("GET /posts/{post_id}", { status: 200, body: { ...post, directory } });
    const open = await api.readPost(post.post_id, signal);
    expect(open).not.toHaveProperty("value.readers");
    await api.readComments(post.post_id, null, signal);
    expect(inProject()).toEqual([]);

    hub.queue("GET /posts/{post_id}", problem(404, "post_not_found"));
    hub.queue("GET /posts/{post_id}/in-project", { status: 200, body: { ...post, directory } });
    expect(await api.readPost(post.post_id, signal)).toMatchObject({
      ok: true,
      value: { author: AUTHOR, readers: "project" },
    });
    hub.queue("GET /comments/by-post/{post_id}", problem(404, "post_not_found"));
    hub.queue("GET /comments/by-post/{post_id}/in-project", { status: 200, body: page });
    expect(await api.readComments(post.post_id, null, signal)).toMatchObject({
      ok: true,
      value: { comments: [] },
    });
    expect(inProject()).toMatchObject([{ signed: true }, { signed: true }]);
    hub.queue("GET /comments/by-post/{post_id}/in-project", { status: 200, body: page });
    const before = hub.requests.length;
    expect(await api.readComments(post.post_id, null, signal, true)).toMatchObject({ ok: true });
    expect(hub.requests.slice(before)).toMatchObject([{ signed: true }]);

    const listed = async (membersOnly: boolean) => {
      hub.queue("GET /posts/by-project/{account}", { status: 200, body: signedPage() });
      const read = await api.readProjectPosts("1".repeat(32), null, membersOnly);
      return read.ok ? read.value.posts : [];
    };
    expect(await listed(true)).toMatchObject([{ author: AUTHOR, readers: "project" }]);
    expect(await listed(false)).toEqual([expect.not.objectContaining({ readers: "project" })]);
  });

  it("are asked for only unsigned by who has no account", async () => {
    const hub = fakeHub(crypto, SIGNED_AT);
    const environment = environmentFor(newDevice(), { ...hub, hubRootKey: HUB_ROOT_KEY });
    const visitor = (await startedController(environment)).visitorApi();
    const { signal } = new AbortController();
    hub.queue("GET /comments/by-post/{post_id}", problem(404, "post_not_found"));
    expect(await visitor?.readPost(IMAGE_POST_ID, signal)).toMatchObject({
      problem: { kind: "post_gone" },
    });
    expect(await visitor?.readComments(IMAGE_POST_ID, null, signal)).toEqual({
      ok: true,
      value: null,
    });
    expect(hub.requests.map(({ path }) => path)).toEqual([
      `/posts/${IMAGE_POST_ID}`,
      `/comments/by-post/${IMAGE_POST_ID}`,
    ]);
  });

  it("show a post signed by a revoked device key as unverified, in its place", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage({ entries: ["revoked", "active"] }));
    expect(await api.readFeed(null)).toEqual({
      ok: true,
      value: {
        posts: [
          { kind: "unverified", id: REVOKED_POST_ID },
          expect.objectContaining({
            kind: "text",
            author: AUTHOR,
            parts: [{ kind: "text", text: TEXT }],
          }),
        ],
        nextCursor: null,
      },
    });
  });

  it("read the explore sample unsigned, with a revoked post shown as unverified", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("explore", signedPage({ entries: ["revoked", "active"] }));
    const explore = await api.readExplore(null);
    expect(explore).toEqual({
      ok: true,
      value: {
        posts: [
          { kind: "unverified", id: REVOKED_POST_ID },
          expect.objectContaining({ kind: "text", author: AUTHOR }),
        ],
        nextCursor: null,
      },
    });
    const req = hub.requests.find((r) => r.path === "/posts/explore");
    expect(req).toBeDefined();
    expect(req?.signed).toBe(false);
  });

  it("read the root keys of a page's authors in one request, where a bad one fails alone", async () => {
    const { hub, api } = await signedIn();
    const good = signedPage();
    const strangers = AUTHORS.flatMap((claim) => signedPage({ claim }).posts);
    hub.pages.set("explore", { ...good, posts: [...good.posts, ...strangers] });
    const stated = { statement: ROOT_KEY_STATEMENT, changes: [] };
    const [junk, liar] = AUTHORS;
    // One is no statement, one is of another account, and the hub leaves out the rest.
    const bad = [null, {}, { account: junk, statement: "no base64" }, { account: liar, ...stated }];
    const body = { root_keys: [...bad, { account: AUTHOR, ...stated }] };
    hub.queue("GET /directory/root-keys", { status: 200, body: null }, { status: 200, body });
    const kinds = async () => {
      const explore = await api.readExplore(null);
      return explore.ok && explore.value.posts.map(({ kind }) => kind);
    };
    const unverified = AUTHORS.map(() => "unverified");
    expect(await kinds()).toEqual(["unverified", ...unverified]);
    for (let read = 0; read < 2; read++) expect(await kinds()).toEqual(["text", ...unverified]);
    // The same accounts at the same address, and then without the one that is known.
    const asked = hub.requests.filter(({ path }) => path === "/directory/root-keys");
    const all = [AUTHOR, ...AUTHORS].sort();
    const queries = [all, all, AUTHORS].map((ids) => ids.map((id) => `account=${id}`).join("&"));
    expect(asked.map(({ query }) => query)).toEqual(queries);
    // The author whose post failed for want of its key, once more and past the cache.
    expect(hub.count("GET /directory/accounts/{account}/root-key")).toBe(1);
  });

  it("say of a post that the hub marked it as advertising, and of no other", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, ...page } = signedPage();
    const marked = posts.map((post) => ({ ...post, marked_as_ad: true }));
    hub.pages.set("feed", { ...page, posts: [...marked, ...posts] });
    const feed = await api.readFeed(null);
    expect(feed.ok && feed.value.posts.map((post) => "markedAsAd" in post)).toEqual([true, false]);
  });

  it("read the posts of a topic unsigned, each with its topic unless the app does not know it", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, ...page } = signedPage();
    const tagged = (topic: string) => ({
      status: 200,
      body: { ...page, posts: posts.map((post) => ({ ...post, topic })), next_cursor: "8" },
    });
    hub.queue("GET /posts/by-topic/music", tagged("music"), tagged("tomorrow"));
    expect(await api.readTopic("music", "7")).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text", topic: "music" }], nextCursor: "8" },
    });
    expect(hub.requests.find(({ path }) => path === "/posts/by-topic/music")).toMatchObject({
      query: "cursor=7",
      signed: false,
    });
    const unknown = await api.readTopic("music", null);
    expect(unknown).toMatchObject({ ok: true, value: { posts: [{ kind: "text" }] } });
    expect(unknown).not.toHaveProperty("value.posts.0.topic");
  });

  it("read the list of places and the posts about one unsigned, each with its place", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, ...page } = signedPage();
    const area = { id: "q2079", within: "de-sn", name: { en: "Leipzig", de: "Leipzig" } };
    const list = { areas: [area], with_posts: ["q2079"] };
    hub.queue("GET /posts/areas", { status: 200, body: list });
    hub.queue("GET /posts/by-area/de-sn", {
      status: 200,
      body: { ...page, posts: posts.map((post) => ({ ...post, area })), next_cursor: "8" },
    });
    expect(await api.readAreas()).toEqual({ ok: true, value: list });
    expect(await api.readArea("de-sn", "7")).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text", area }], nextCursor: "8" },
    });
    const asked = hub.requests.filter(({ path }) => /area/.test(path));
    expect(asked).toMatchObject([
      { path: "/posts/areas", signed: false },
      { path: "/posts/by-area/de-sn", query: "cursor=7", signed: false },
    ]);
  });

  it("read a collection unsigned with its words and checked posts, and say of one that ended that it did", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, directory } = signedPage({ entries: ["revoked", "active"] });
    const words = {
      id: B,
      title: { en: "Quiet water", de: "Stilles Wasser" },
      sentence: { en: "Lakes before the day begins.", de: "Seen, bevor der Tag beginnt." },
      ends_at: SIGNED_AT + 86_400,
    };
    hub.queue(
      "GET /posts/collections/{account}",
      { status: 200, body: { ...words, rule: "chosen_by_staff", posts, directory } },
      problem(404, "collection_not_found"),
      problem(503, "hub_key_unusable"),
    );
    expect(await api.readCollection(B)).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "unverified" }, { kind: "text" }], nextCursor: null, meta: words },
    });
    expect(hub.requests.find(({ path }) => path === `/posts/collections/${B}`)?.signed).toBe(false);
    const gone = { kind: "collection_gone" };
    expect(await api.readCollection(B)).toEqual({ ok: false, problem: gone });
    expect(await api.readCollection(B)).not.toMatchObject({ problem: gone });
  });

  it("show a post with an image as its text and its image's alt text, checked with its manifest", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage({ entries: ["image"] }));
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: {
        posts: [
          {
            id: IMAGE_POST_ID,
            kind: "text",
            author: AUTHOR,
            parts: [
              { kind: "text", text: IMAGE_TEXT },
              {
                kind: "image",
                image: {
                  original: crypto.contentIdText(new TextEncoder().encode("the fixture's image")),
                  altText: IMAGE_ALT,
                  mediaType: "image/jpeg",
                  size: 1000,
                  ratio: 1,
                  // The fixture's manifest names no provider.
                  locations: [],
                  hints: null,
                },
              },
            ],
          },
        ],
      },
    });
    // Without the manifest the post does not verify.
    hub.pages.set("feed", signedPage({ entries: ["image"], withoutManifests: true }));
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: { posts: [{ id: IMAGE_POST_ID, kind: "unverified" }] },
    });
  });

  it("withhold a post with an image the manifest's entries do not describe", async () => {
    // A client core whose list of a post's images misses one: the post
    // cannot be shown as its author signed it, so none of it shows.
    const { hub, api } = await signedIn({
      loadCore: async () => ({ ...core, imagesOf: () => [] }),
    });
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage({ entries: ["image"] }));
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: { posts: [{ id: IMAGE_POST_ID, kind: "unverified" }] },
    });
  });

  it("name who paid beside their author's label, each organisation read once, and stay without a name that cannot be read", async () => {
    const verify = ViewerState.prototype.verifyPost;
    let paidPartnership = true;
    jest.spyOn(ViewerState.prototype, "verifyPost").mockImplementation(function (
      this: ViewerState,
      input,
    ) {
      return { ...verify.call(this, input), paidPartnership };
    });
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, ...page } = signedPage({ entries: ["active", "image", "active"] });
    const paid = [B, B, C];
    hub.pages.set("feed", { ...page, posts: posts.map((p, at) => ({ ...p, paid_by: paid[at] })) });
    const named = { id: B, name: "Studio North", website: "https://north.example" };
    hub.queue("GET /organisations/{account}/page", { status: 200, body: named });
    const payers = async () => {
      const read = await api.readFeed(null);
      return read.ok && read.value.posts.map((post) => post.kind === "text" && post.paidBy);
    };
    const payer = { id: B, name: "Studio North" };
    expect(await payers()).toEqual([payer, payer, undefined]);
    expect(hub.count("GET /organisations/{account}/page")).toBe(2);
    // The hub cannot put a name on a post that its author did not label.
    paidPartnership = false;
    hub.queue("GET /organisations/{account}/page", { status: 200, body: named });
    expect(await payers()).toEqual([undefined, undefined, undefined]);
  });

  it("keep the place of each run of blocks the app cannot show, and of a post of nothing else", async () => {
    // The fixture signs text and an image. This client core answers as for
    // a verified post with these blocks around them.
    let blocks = (signed: readonly PostBlock[]): readonly PostBlock[] => signed;
    const verify = ViewerState.prototype.verifyPost;
    jest.spyOn(ViewerState.prototype, "verifyPost").mockImplementation(function (
      this: ViewerState,
      input,
    ) {
      const post = verify.call(this, input);
      return { ...post, blocks: blocks(post.blocks) };
    });
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage({ entries: ["image"] }));
    const parts = async () => {
      const feed = await api.readFeed(null);
      const post = feed.ok ? feed.value.posts[0] : undefined;
      return post?.kind === "text" && post.author === AUTHOR ? post.parts : null;
    };
    const video = { ...NO_BLOCK, typeCode: 3 };
    const later = { ...NO_BLOCK, typeCode: 9 };
    const text = { kind: "text", text: IMAGE_TEXT };
    const image = { kind: "image", image: expect.objectContaining({ altText: IMAGE_ALT }) };
    const card = { kind: "unsupported" };

    blocks = ([words, photo]) => [later, ...some(words), video, later, ...some(photo), later];
    expect(await parts()).toEqual([card, text, card, image, card]);
    blocks = () => [video, later];
    expect(await parts()).toEqual([card]);
    // Posts protocol section 10.2: an image of a media type nobody here knows.
    blocks = ([words, photo]) => [
      ...some(words),
      ...some(photo).map((block) => ({ ...block, imageMediaType: null })),
    ];
    expect(await parts()).toEqual([text, card]);
  });

  it("keep the root key pinned when the hub states another one later in the session", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    await api.readFeed(null);
    // The hub now names another key for the author: a key it made up, or
    // garbage. The pin decides, and the hub is not asked again.
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT.slice(0, -8));
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text", author: AUTHOR }] },
    });
    expect(rootKeyRequests(hub, AUTHOR)).toBe(1);
  });

  it.each([
    ["has no root key for the claimed author", false],
    ["states the signer's root key for the claimed author", true],
  ])(
    "show as unverified when the envelope claims another author and the hub %s",
    async (_, lie) => {
      const { hub, api } = await signedIn();
      hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
      if (lie) hub.rootKeys.set(B, ROOT_KEY_STATEMENT);
      hub.pages.set("feed", signedPage({ claim: B }));
      const feed = await api.readFeed(null);
      expect(feed).toEqual({
        ok: true,
        value: { posts: [{ kind: "unverified", id: expect.any(String) }], nextCursor: null },
      });
    },
  );
});

const none = {
  language: null,
  paidPartnership: false,
  photos: [],
  recording: null,
  organisation: null,
  commentsFrom: "everyone" as const,
  topic: null,
};

describe("where an own post shows", () => {
  it("comes from the list of the own posts, and a hub without one is asked for the public one", async () => {
    const { hub, api } = await signedIn();
    const own = "GET /posts/own";
    hub.queue(own, { status: 200, body: { posts: [], directory: EMPTY, next_cursor: "c" } });
    expect(await api.readPosts(null)).toEqual({ ok: true, value: { posts: [], nextCursor: "c" } });
    hub.queue(own, { status: 404, body: { code: "page_not_found" } });
    expect(await api.readPosts(null)).toEqual({ ok: true, value: { posts: [], nextCursor: null } });
    hub.queue(own, { status: 503, body: { code: "busy" } });
    expect(await api.readPosts(null)).toMatchObject({ ok: false });
  });

  it("stands beside the verified post as the hub sent it", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const page = signedPage();
    const at = { organisation: B, on_timeline: false, readers: "author" as const };
    const posts = page.posts.map((post) => ({ ...post, ...at }));
    hub.pages.set("feed", { ...page, posts });
    expect(await api.readFeed(null)).toMatchObject({
      value: {
        posts: [
          {
            kind: "text",
            places: { organisation: B, project: null, onTimeline: false },
            readers: "author",
          },
        ],
      },
    });
  });

  it("goes with a new post as whose comments it takes and its topic do, and a post without them names none", async () => {
    const { api } = await signedIn();
    const pending = (places: PostPlaces, commentsFrom: CommentsFrom, topic: Topic | null) => {
      const post = { ...none, text: "Dusk", places, commentsFrom, topic };
      const prepared = api.preparePost(post, null);
      return prepared.ok ? prepared.pending : null;
    };
    expect(
      pending({ organisation: null, project: B, onTimeline: false }, "followers", "music"),
    ).toMatchObject({
      pages: { organisation: null, project: B, on_timeline: false },
      comments: "followers",
      topic: "music",
    });
    expect(pending(ON_PROFILE, "everyone", null)).toMatchObject({
      pages: null,
      comments: null,
      topic: null,
    });
  });
});

describe("a post by an organisation", () => {
  it("goes out only with the key that the hub shares with this device", async () => {
    const { hub, api } = await signedIn();
    const at = { organisation: null, project: null, onTimeline: true };
    const prepared = api.preparePost({ ...none, text: "Dusk", places: at, organisation: B }, null);
    if (!prepared.ok) throw new Error(prepared.fault.code);
    const store = api.pendingStore();
    const pending = store.put(prepared.pending);
    const bytes = () => Promise.reject(new Error("it has no file"));
    expect(await api.publishPost({ pending, bytes, save: store.save })).toMatchObject({
      kind: "refused",
      refusal: { code: "voice_key_ended" },
      pending: { organisation: B, post: null },
    });
    expect(hub.count("GET /identity/key-shares")).toBe(1);
    expect(await api.signStory("Dusk", null, false, B, null)).toEqual({
      ok: false,
      problem: { kind: "voice", why: "key" },
    });
  });

  it("is deleted for the organisation, and says so once the account may not", async () => {
    const { hub, api } = await signedIn();
    const lost = { ok: false, problem: { kind: "voice", why: "delete" } };
    const done = { status: 204, body: null };
    for (const [route, remove] of [
      ["DELETE /posts/{post_id}", api.deletePost],
      ["DELETE /stories/{post_id}", api.deleteStory],
    ] as const) {
      hub.queue(route, done, problem(404, "organisation_not_found"));
      expect(await remove(IMAGE_POST_ID, B)).toEqual({ ok: true, value: null });
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
      expect(await remove(IMAGE_POST_ID, B)).toEqual(lost);
    }
  });

  it("has its topic, its place and where it shows set for the organisation, and says so once the account may not", async () => {
    const { hub, api } = await signedIn();
    const done = { status: 204, body: null };
    for (const [route, set, why] of [
      ["topic", () => api.setTopic(IMAGE_POST_ID, "music", B), "topic"],
      ["area", () => api.setArea(IMAGE_POST_ID, "q2079", B), "area"],
      ["pages", () => api.placePost(IMAGE_POST_ID, ON_PROFILE, B), "place"],
    ] as const) {
      hub.queue(`PUT /posts/{post_id}/${route}`, done, problem(404, "organisation_not_found"));
      expect(await set()).toEqual({ ok: true, value: null });
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
      expect(await set()).toEqual({ ok: false, problem: { kind: "voice", why } });
    }
  });

  it("is kept out of collections for the organisation, alone or with all others, and says so once the account may not", async () => {
    const { hub, api } = await signedIn();
    const done = { status: 204, body: null };
    const lost = { ok: false, problem: { kind: "voice", why: "collections" } };
    for (const [route, keep] of [
      ["PUT /posts/{post_id}/collections", () => api.keepOut(IMAGE_POST_ID, true, B)],
      ["PUT /posts/collections/mine", () => api.keepAllOut(true, B)],
    ] as const) {
      hub.queue(route, done, problem(404, "organisation_not_found"));
      expect(await keep()).toEqual({ ok: true, value: null });
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
      expect(await keep()).toEqual(lost);
    }
    hub.queue("GET /posts/collections/mine", problem(404, "organisation_not_found"));
    expect(await api.readOwnCollections(B)).toEqual(lost);
    expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
  });

  it("has its comments managed for the organisation, and says so once the account may not", async () => {
    const { hub, api } = await signedIn();
    const lost = { ok: false, problem: { kind: "voice", why: "comments" } };
    const done = { status: 204, body: null };
    const { signal } = new AbortController();
    const directory = { key_standings: [], hub_key_certificates: [] };
    const page = { status: 200, body: { comments: [], directory, next_cursor: null } };
    const listed = { ok: true, value: { comments: [], failed: false, nextCursor: null } };
    for (const [route, change, answer = done, value = { ok: true, value: "done" }] of [
      ["PUT /comments/{post_id}/hidden", () => api.setCommentHidden(IMAGE_POST_ID, true, B)],
      ["DELETE /comments/{post_id}/hidden", () => api.setCommentHidden(IMAGE_POST_ID, false, B)],
      ["PUT /comments/{post_id}/pinned", () => api.setCommentPinned(IMAGE_POST_ID, true, B)],
      ["DELETE /comments/{post_id}/pinned", () => api.setCommentPinned(IMAGE_POST_ID, false, B)],
      [
        "PUT /comments/by-post/{post_id}/closed",
        () => api.setCommentsFrom(IMAGE_POST_ID, "nobody", B),
      ],
      [
        "DELETE /comments/by-post/{post_id}/closed",
        () => api.setCommentsFrom(IMAGE_POST_ID, "everyone", B),
      ],
      [
        "GET /comments/by-post/{post_id}/hidden",
        () => api.readHiddenComments(IMAGE_POST_ID, null, signal, B),
        page,
        listed,
      ],
    ] as const) {
      hub.queue(route, answer, problem(404, "organisation_not_found"));
      expect(await change()).toEqual(value);
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
      expect(await change()).toEqual(lost);
    }
    hub.queue("PUT /comments/by-post/{post_id}/closed", problem(404, "post_not_found"));
    expect(await api.setCommentsFrom(IMAGE_POST_ID, "followers", B)).toEqual({
      ok: true,
      value: "gone",
    });
    expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}&except=followers` });
  });

  it("has its views read for the organisation, and shows none once the account may not", async () => {
    const { hub, api } = await signedIn();
    const answer = { status: 200, body: { counts: [{ id: IMAGE_POST_ID, views: 12 }] } };
    for (const kind of ["posts", "stories"] as const) {
      hub.queue(`GET /${kind}/views`, answer, problem(404, "organisation_not_found"));
      const read = () => api.readOwnViews(kind, IMAGE_POST_ID, B);
      expect(await read()).toEqual({ ok: true, value: 12 });
      const query = `ids=${IMAGE_POST_ID}&organisation=${B}`;
      expect(hub.requests.at(-1)).toMatchObject({ query, signed: true });
      expect(await read()).toEqual({ ok: true, value: null });
    }
  });

  it("is protected by blocks of the organisation, and says so once the account may not", async () => {
    const { hub, api } = await signedIn();
    const blocks = api.blocksOf(B);
    const lost = { ok: false, problem: { kind: "voice", why: "blocks" } };
    const done = { status: 204, body: null };
    const began = { status: 201, body: { account: C, blocked: true } };
    for (const [route, ask, answer, value] of [
      ["PUT /social/blocks/{account}", () => blocks.setBlock(C, true), began, null],
      ["DELETE /social/blocks/{account}", () => blocks.setBlock(C, false), done, null],
      [
        "GET /social/blocks/{account}",
        () => blocks.readBlock(C),
        { status: 200, body: { account: C, blocked: true } },
        true,
      ],
      [
        "GET /social/blocks",
        () => blocks.readBlocks(null, 7),
        { status: 200, body: { accounts: [{ account: C }], next_cursor: null } },
        { accounts: [C], nextCursor: null },
      ],
    ] as const) {
      hub.queue(route, answer, problem(404, "organisation_not_found"));
      expect(await ask()).toMatchObject({ ok: true, value });
      const { query, signed } = hub.requests.at(-1) ?? {};
      expect([query?.split("&")[0], signed]).toEqual([`organisation=${B}`, true]);
      expect(await ask()).toEqual(lost);
    }
  });

  it("has its decisions read and contested for the organisation, until the account may not", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const lost = { ok: false, problem: { kind: "voice", why: "decisions" } };
    const refusal = problem(404, "organisation_not_found");
    const asked = { query: `organisation=${AUTHOR}`, signed: true };
    const { posts, directory } = signedPage({ entries: ["image"] });
    hub.queue("GET /posts/withheld/{post_id}", {
      status: 200,
      body: { ...posts[0], directory, delisted: [] },
    });
    expect(await api.readWithheldPost(IMAGE_POST_ID, AUTHOR)).toMatchObject({
      ok: true,
      value: { post: { id: IMAGE_POST_ID, kind: "text", author: AUTHOR } },
    });
    expect(hub.requests.find(({ path }) => path.includes("/withheld/"))).toMatchObject(asked);
    const none = { statements: [], comment_statements: [], next_cursor: null };
    hub.queue("GET /moderation/statements", { status: 200, body: none }, refusal);
    expect(await api.readStatements(null, AUTHOR)).toMatchObject({ value: { statements: [] } });
    expect(hub.requests.at(-1)).toMatchObject(asked);
    expect(await api.readStatements(null, AUTHOR)).toEqual(lost);
    const received = { complaint_id: B, received_at: SIGNED_AT };
    hub.queue("POST /moderation/complaints", { status: 201, body: received }, refusal);
    const complain = () => api.lodgeComplaint({ case_id: B }, "It quotes the law.", AUTHOR);
    expect(await complain()).toEqual({ ok: true, value: received });
    expect(hub.requests.at(-1)).toMatchObject(asked);
    expect(await complain()).toEqual(lost);
  });

  it("has a request reported and its reports read for the organisation, until the account may not", async () => {
    const { hub, api } = await signedIn();
    const lost = { ok: false, problem: { kind: "voice", why: "reports" } };
    const refusal = problem(404, "organisation_not_found");
    const asked = { query: `organisation=${AUTHOR}`, signed: true };
    const received = { report_id: B, received_at: SIGNED_AT };
    hub.queue(
      "POST /moderation/reports",
      { status: 201, body: received },
      refusal,
      problem(403, "reports_set_aside"),
    );
    const named = { collaboration_request_id: B, category: "fraud", ground: "guideline" } as const;
    const report = () => api.reportPost({ ...named, explanation: "It asks for a fee." }, AUTHOR);
    expect(await report()).toEqual({ ok: true, value: { ...received, repeat: false } });
    expect(hub.requests.at(-1)).toMatchObject(asked);
    expect(await report()).toEqual(lost);
    // Its reports are set aside, not those of the account.
    const setAside = { kind: "voice", why: "reports_set_aside" };
    expect(await report()).toEqual({ ok: false, problem: setAside });
    const none = { reports: [], comment_reports: [], next_cursor: null };
    hub.queue("GET /moderation/reports", { status: 200, body: none }, refusal);
    expect(await api.readReports(null, AUTHOR)).toMatchObject({ value: { reports: [] } });
    expect(hub.requests.at(-1)).toMatchObject(asked);
    expect(await api.readReports(null, AUTHOR)).toEqual(lost);
  });

  it("has its notifications read for the organisation, until the account may not", async () => {
    const { hub, api } = await signedIn();
    const read = () => api.readNotifications({ cursor: "7", newerThan: null }, AUTHOR);
    hub.queue(
      "GET /notifications/mine",
      { status: 200, body: { notifications: [], next_cursor: null } },
      problem(404, "organisation_not_found"),
    );
    expect(await read()).toEqual({ ok: true, value: { notifications: [], nextCursor: null } });
    expect(hub.requests.at(-1)).toMatchObject({
      query: `organisation=${AUTHOR}&cursor=7`,
      signed: true,
    });
    expect(await read()).toEqual({ ok: false, problem: { kind: "voice", why: "notifications" } });
  });

  it("stands in the list of all of them for a member, until the account is none", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    const { posts, directory } = signedPage();
    const at = { organisation: null, project: null, on_timeline: true, readers: "author" };
    hub.queue(
      "GET /posts/own",
      {
        status: 200,
        body: { posts: posts.map((post) => ({ ...post, ...at })), directory, next_cursor: "c" },
      },
      problem(404, "organisation_not_found"),
    );
    const read = () => api.readPosts("b", AUTHOR);
    expect(await read()).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text", author: AUTHOR, readers: "author" }], nextCursor: "c" },
    });
    expect(hub.requests.find(({ path }) => path.endsWith("/posts/own"))).toMatchObject({
      query: `organisation=${AUTHOR}&cursor=b`,
      signed: true,
    });
    expect(await read()).toEqual({ ok: false, problem: { kind: "voice", why: "posts" } });
  });

  it("has its projects made, published, joined and left for the organisation, as role and page allow", async () => {
    const { hub, api } = await signedIn();
    const projects = api.projectsOf(AUTHOR);
    const refused = (code: string) => ({ ok: false, problem: { kind: "project", code } });
    const empty = { items: [], nextCursor: null };
    const page = { projects: [], invitations: [], next_cursor: null };
    const members = { members: [], next_cursor: null };
    const moss = { id: B, name: "Moss", description: "", role: "owner" };
    const owned = expect.objectContaining({ id: B, role: "owner" });
    const words = { name: "Moss", description: "", creationKey: C };
    for (const [route, act, status, body, value] of [
      ["GET /projects", () => projects.list(null), 200, page, empty],
      ["GET /projects/invitations", () => projects.readReceivedInvitations(null), 200, page, empty],
      ["GET /projects/{account}", () => projects.read(B), 200, moss, owned],
      ["POST /projects", () => projects.create(words), 201, moss, owned],
      ["PUT /projects/{account}/publication", () => projects.announce(B), 200, moss, owned],
      ["DELETE /projects/{account}/publication", () => projects.callOff(B), 200, moss, owned],
      ["POST /projects/{account}/archive", () => projects.archive(B), 204, null, null],
      [
        "GET /projects/{account}/members",
        () => projects.readMembers(B, null),
        200,
        { members: [], next_cursor: null },
        empty,
      ],
      [
        `POST /projects/{account}/invitations/${C}/accept`,
        () => projects.acceptInvitation(B, C),
        200,
        { project: B },
        null,
      ],
      [
        `DELETE /projects/{account}/invitations/${C}`,
        () => projects.endInvitation(B, C),
        204,
        null,
        null,
      ],
      ["POST /projects/{account}/leave", () => projects.leave(B), 204, null, null],
      ["GET /projects/{account}/members", () => projects.readMembers(B, null), 200, members, empty],
      [
        "GET /projects/{account}/invitations",
        () => projects.readSentInvitations(B, null),
        200,
        page,
        empty,
      ],
      [
        "POST /projects/{account}/invitations",
        () => projects.invite(B, C, "admin"),
        201,
        { id: C },
        null,
      ],
      [
        `DELETE /projects/{account}/members/${C}`,
        () => projects.removeMember(B, C),
        204,
        null,
        null,
      ],
      ["GET /projects/{account}/named", () => projects.readNamed(B), 200, { people: [C] }, [C]],
      [`PUT /projects/{account}/named/${C}`, () => projects.setNamed(B, C, true), 204, null, null],
      [
        `DELETE /projects/{account}/named/${C}`,
        () => projects.setNamed(B, C, false),
        204,
        null,
        null,
      ],
    ] as const) {
      hub.queue(
        route,
        { status, body },
        problem(404, "organisation_not_found"),
        problem(409, "page_not_public"),
      );
      expect(await act()).toEqual({ ok: true, value });
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${AUTHOR}`, signed: true });
      expect(await act()).toEqual(refused("organisation_not_found"));
      expect(await act()).toEqual(refused("page_not_public"));
    }
  });

  it("has its usage read for the organisation, until the account may not", async () => {
    const { hub, api } = await signedIn();
    const none = { days: [], next_before: null };
    const refusal = problem(404, "organisation_not_found");
    hub.queue("GET /costs/usage", { status: 200, body: none }, refusal);
    const read = () => api.readUsage("2026-12-10", AUTHOR);
    expect(await read()).toEqual({ ok: true, value: none });
    expect(hub.requests.at(-1)).toMatchObject({
      query: `organisation=${AUTHOR}&before=2026-12-10`,
      signed: true,
    });
    expect(await read()).toEqual({ ok: false, problem: { kind: "voice", why: "usage" } });
  });

  it("has its computer read, connected and disconnected for the organisation, as role and device allow", async () => {
    const { hub, api } = await signedIn();
    const node = { provider_id: B, base_url: "https://node.example.com" };
    const refusals = [problem(403, "device_too_new"), problem(404, "organisation_not_found")];
    hub.queue("GET /media/nodes", { status: 200, body: { node } }, ...refusals.slice(1));
    hub.queue("POST /media/nodes", { status: 200, body: node }, ...refusals);
    hub.queue("DELETE /media/nodes", { status: 204, body: null }, ...refusals);
    const lost = { ok: false, problem: { kind: "voice", why: "node" } };
    const young = { ok: false, problem: { kind: "node", code: "device_too_new" } };
    const asked = { query: `organisation=${AUTHOR}`, signed: true };
    for (const [act, done, ...refused] of [
      [() => api.readNode(AUTHOR), node, lost],
      [() => api.connectNode("code", AUTHOR), node, young, lost],
      [() => api.disconnectNode(AUTHOR), null, young, lost],
    ] as const) {
      expect(await act()).toEqual({ ok: true, value: done });
      expect(hub.requests.at(-1)).toMatchObject(asked);
      for (const refusal of refused) expect(await act()).toEqual(refusal);
    }
  });

  it("names who published it to those the hub tells, and nobody by a malformed answer", async () => {
    const { hub, api } = await signedIn();
    for (const [route, what] of [
      ["GET /posts/{post_id}/publisher", "post"],
      ["GET /stories/{post_id}/publisher", "story"],
    ] as const) {
      const by = (published_by: unknown) => ({ status: 200, body: { published_by } });
      hub.queue(route, by(C), by(null), by("mira"), problem(404, "organisation_not_found"));
      const read = () => api.readPublisher(what, IMAGE_POST_ID, B);
      expect(await read()).toEqual({ ok: true, value: { account: C } });
      expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
      expect(await read()).toEqual({ ok: true, value: { account: null } });
      expect(await read()).toEqual({ ok: false, problem: { kind: "unexpected" } });
      expect(await read()).toEqual({ ok: true, value: null });
    }
  });

  it("goes nowhere as a story that the hub lets nobody mention that account in", async () => {
    const { hub, api } = await signedIn();
    const signed = await api.signStory("Dusk", null, false, null, B);
    if (!signed.ok) throw new Error(signed.problem.kind);
    hub.queue("PUT /stories/{post_id}", problem(409, "mention_refused"));
    expect(await api.publishStory(signed.value, null, new AbortController().signal)).toEqual({
      ok: false,
      problem: { kind: "mention_refused" },
    });
  });

  it("goes into a project with what its author read, and says why the hub does not take it", async () => {
    const { hub, api } = await signedIn();
    const signed = await api.signStory("Dusk", null, false, null, null);
    if (!signed.ok) throw new Error(signed.problem.kind);
    const send = (membersOnly: boolean) =>
      api.publishStory(signed.value, null, new AbortController().signal, null, null, {
        ...{ id: B, membersOnly },
      });
    const route = "PUT /stories/{post_id}";
    hub.queue(route, problem(409, "project_public"), problem(404, "page_not_found"));
    const refusal = (why: string) => ({ ok: false, problem: { kind: "story_not_placed", why } });
    expect(await send(true)).toEqual(refusal("now_public"));
    expect(JSON.parse(hub.bodies.at(-1) ?? "")).toMatchObject({ project: B, members_only: true });
    expect(await send(false)).toEqual(refusal("no_member"));
    expect(JSON.parse(hub.bodies.at(-1) ?? "")).not.toHaveProperty("members_only");
  });

  it("loses the name of the account that takes it out, by a signed request", async () => {
    const { hub, api } = await signedIn();
    const route = "DELETE /stories/{post_id}/mention";
    hub.queue(route, { status: 204, body: null }, problem(503, "unavailable"));
    expect(await api.endStoryMention(IMAGE_POST_ID)).toEqual({ ok: true, value: null });
    expect(hub.requests.at(-1)).toMatchObject({ method: "DELETE", signed: true });
    expect(await api.endStoryMention(IMAGE_POST_ID)).toMatchObject({ ok: false });
  });

  it("goes nowhere as a story whose key ended after this device signed it", async () => {
    const { hub, api } = await signedIn();
    const signed = await api.signStory("Dusk", null, false, null, null);
    if (!signed.ok) throw new Error(signed.problem.kind);
    hub.queue("PUT /stories/{post_id}", problem(403, "wrong_signer"));
    expect(await api.publishStory(signed.value, B, new AbortController().signal)).toEqual({
      ok: false,
      problem: { kind: "voice", why: "key" },
    });
  });
});

it("signs a sound with its title and its cover, and refuses a description of the cover over the limit", async () => {
  const { api } = await signedIn();
  const cover = { contentId: `01${"c0".repeat(32)}`, size: 9, altText: " A tower.\n" };
  const file = { contentId: `01${"50".repeat(32)}`, size: 8, durationMillis: 900 };
  const prepared = (altText: string) => {
    const recording = { ...file, words: " Bells ", poster: null, cover: { ...cover, altText } };
    const words = { text: "", language: null, paidPartnership: false, photos: [], recording };
    const ways = { places: ON_PROFILE, commentsFrom: "everyone", topic: null } as const;
    return api.preparePost({ ...words, ...ways, organisation: null }, null);
  };
  const sound = { ...file, title: "Bells", cover: { ...cover, altText: "A tower." } };
  expect(prepared(cover.altText)).toMatchObject({
    pending: { blocks: [{ kind: "sound", sound }] },
  });
  const over = { ok: false, fault: { code: "too_long", block: 0 } };
  expect(prepared("a".repeat(70_000))).toEqual(over);
});

describe("posts that claim the own account", () => {
  it("verify nothing with a root key that the hub made up for the own account", async () => {
    // The hub hands this device the fixture's account id, and states a
    // root key for it that the hub chose: the fixture's, which signed the
    // post. The device's own root key is another one.
    const { hub, api } = await signedIn({ own: AUTHOR });
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    hub.pages.set(AUTHOR, signedPage());
    const unverified = {
      ok: true,
      value: { posts: [{ kind: "unverified", id: expect.any(String) }], nextCursor: null },
    };
    expect(await api.readFeed(null)).toEqual(unverified);
    expect(await api.readPostsOf(AUTHOR, null)).toEqual(unverified);
    expect(await api.readPosts(null)).toEqual(unverified);
  });
});

describe("comments", () => {
  it("verify a writer against the key the feed pinned, and the hub states no other", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    expect(await api.readFeed(null)).toMatchObject({
      ok: true,
      value: { posts: [{ kind: "text" }] },
    });
    // A comment that claims the author. Its signature is no one's, so it
    // fails whatever key it is checked against; what counts is that the
    // read asks the hub for no statement that could replace the pin.
    const envelope = new Uint8Array(80);
    envelope.set([0x77, 0x73, 0x73, 0x70]);
    envelope[5] = 64;
    envelope.set(core.fromHex(AUTHOR), 43);
    hub.queue("GET /comments/by-post/{post_id}", {
      status: 200,
      body: {
        comments: [
          {
            comment_id: "0".repeat(64),
            comment: core.toBase64Url(envelope),
            record: core.toBase64Url(new Uint8Array(8)),
            published_at: SIGNED_AT,
          },
        ],
        directory: { key_standings: [], hub_key_certificates: [] },
        next_cursor: null,
      },
    });
    const signal = new AbortController().signal;
    expect(await api.readComments(IMAGE_POST_ID, null, signal)).toEqual({
      ok: true,
      value: { comments: [], failed: true, nextCursor: null },
    });
    expect(rootKeyRequests(hub, AUTHOR)).toBe(1);
  });

  it("of the own account show a state, reason or appeal the app does not know as none it knows, and say that one did not verify", async () => {
    const own = (id: string, text: string, unsigned: object) => ({
      comment: { commentIdText: id, postIdText: IMAGE_POST_ID, text },
      reason: null,
      appeal: null,
      ...unsigned,
    });
    // The hub's words of a later version, around comments that verified.
    const page = {
      ok: true,
      comments: [
        own("1", "Later state.", { state: "on_appeal" }),
        own("2", "Odd reason.", { state: "held", reason: "spam", appeal: "under_review" }),
      ],
      failed: 1,
      failedIds: ["3"],
      nextCursor: null,
    } as unknown as Awaited<ReturnType<typeof core.readOwnComments>>;
    const { api } = await signedIn({
      loadCore: async () => ({ ...core, readOwnComments: async () => page }),
    });
    const signal = new AbortController().signal;
    expect(await api.readOwnComments(IMAGE_POST_ID, signal)).toEqual({
      ok: true,
      value: {
        comments: [
          { id: "1", text: "Later state.", state: "unknown", reason: null, appeal: null },
          { id: "2", text: "Odd reason.", state: "held", reason: null, appeal: "unknown" },
        ],
        failed: true,
      },
    });
    // Only the comments of the post asked for, or those of any post.
    const ids = async (post: string | null) => {
      const read = await api.readOwnComments(post);
      return read.ok && read.value.comments.map(({ id }) => id);
    };
    expect(await ids(`01${"f".repeat(64)}`)).toEqual([]);
    expect(await ids(null)).toEqual(["1", "2"]);
  });

  it("of the own account are read no further than OWN_COMMENTS_PAGES pages", async () => {
    const { hub, api } = await signedIn();
    const directory = { key_standings: [], hub_key_certificates: [] };
    const endless = { status: 200, body: { comments: [], directory, next_cursor: "more" } };
    hub.queue(
      "GET /comments/mine",
      ...Array.from({ length: OWN_COMMENTS_PAGES + 1 }, () => endless),
    );
    const signal = new AbortController().signal;
    expect(await api.readOwnComments(IMAGE_POST_ID, signal)).toEqual({
      ok: false,
      problem: { kind: "server" },
    });
    expect(hub.count("GET /comments/mine")).toBe(OWN_COMMENTS_PAGES);
  });
});

describe("profiles", () => {
  const profile = (account: string, handle: string) => ({
    account,
    handle,
    display_name: handle,
    bio: null,
    created_at: SIGNED_AT,
    updated_at: SIGNED_AT,
    removed_fields: [],
    held_handles: [],
    next_handle_change_at: null,
  });

  it("are the ones asked for", async () => {
    const { hub, api } = await signedIn();
    hub.profiles.set(B, profile(B, "bea"));
    expect(await api.readProfileOf(B)).toMatchObject({ ok: true, value: { account: B } });
    expect(await api.readProfileByHandle("bea")).toMatchObject({
      ok: true,
      value: { account: B, handle: "bea" },
    });
  });

  it("show also from an account that only signed-in people may read", async () => {
    const { hub, api } = await signedIn();
    hub.profiles.set(B, profile(B, "bea"));
    hub.closed.add(B);
    expect(await api.readProfileOf(B)).toMatchObject({ ok: true, value: { account: B } });
  });

  it("are refused when the hub answers for another account or handle", async () => {
    const { hub, api } = await signedIn();
    hub.profiles.set(B, profile(B, "bea"));
    hub.queue("GET /profiles/by-account/{account}", { status: 200, body: profile(C, "cy") });
    expect(await api.readProfileOf(B)).toEqual({ ok: false, problem: { kind: "unexpected" } });
    hub.queue("GET /profiles/bea", { status: 200, body: profile(C, "cy") });
    expect(await api.readProfileByHandle("bea")).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
  });

  it("of another account never name the author of a feed post", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    hub.queue("GET /profiles/by-account", {
      status: 200,
      body: { profiles: [profile(B, "bea")], not_found: [], sign_in_required: [] },
    });
    const { feed } = storesFor(api);
    await feed.load();
    expect(feed.getSnapshot().items).toEqual([
      expect.objectContaining({
        post: expect.objectContaining({ kind: "text", author: AUTHOR }),
        byline: { kind: "unknown" },
      }),
    ]);
  });

  it("of the authors of a page come in one request, where one that fails fails alone", async () => {
    const { hub, api } = await signedIn();
    const [nobody = "", closed = "", lied = "", ...named] = AUTHORS;
    const profiles = [null, {}, profile(B, "bea"), ...named.map((id) => profile(id, "fern"))];
    const body = { profiles, not_found: [nobody, B], sign_in_required: [closed] };
    hub.queue("GET /profiles/by-account", { status: 200, body });
    const known = new Map([[C, { kind: "none" } as const]]);
    const bylines = await bylinesOf(api, [...AUTHORS, ...AUTHORS, C], known, false);
    expect(hub.count("GET /profiles/by-account")).toBe(1);
    expect(hub.count("GET /profiles/by-account/{account}")).toBe(0);
    expect(bylines.size).toBe(AUTHORS.length + 1);
    expect(bylines.get(nobody)).toEqual({ kind: "none" });
    for (const id of [closed, lied]) expect(bylines.get(id)).toEqual({ kind: "unknown" });
    for (const account of named) {
      expect(bylines.get(account)).toMatchObject({ kind: "profile", profile: { account } });
    }
    hub.queue("GET /profiles/by-account", { status: 200, body: null });
    expect(await bylinesOf(api, [C], new Map(), false)).toEqual(
      new Map([[C, { kind: "unknown" }]]),
    );
  });
});

describe("a search of posts and one of projects", () => {
  it("go out unsigned with the words and the order, and an answer is checked", async () => {
    const { hub, api } = await signedIn();
    const { signal } = new AbortController();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.queue("GET /posts/search", {
      status: 200,
      body: signedPage({ entries: ["revoked", "active"] }),
    });
    expect(await api.searchPosts("fern", "oldest", null, signal)).toEqual({
      ok: true,
      value: {
        posts: [
          { kind: "unverified", id: REVOKED_POST_ID },
          expect.objectContaining({ kind: "text", author: AUTHOR }),
        ],
        nextCursor: null,
      },
    });
    const project = { id: B, name: "Fern", description: "" };
    const answers = [project, { ...project, id: "b/../c" }].map((one) => ({
      status: 200,
      body: { projects: [one], next_cursor: "n1" },
    }));
    for (const answer of answers) hub.queue("GET /projects/search", answer);
    expect(await api.projects.search("fern", "newest", null, signal)).toEqual({
      ok: true,
      value: { items: [project], nextCursor: "n1" },
    });
    expect(await api.projects.search("fern", "newest", "n1", signal)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    const sent = hub.requests.filter(({ path }) => path.endsWith("/search"));
    expect(sent.map(({ path, query, signed }) => [path, query, signed])).toEqual([
      ["/posts/search", "q=fern&sort=oldest", false],
      ["/projects/search", "q=fern&sort=newest", false],
      ["/projects/search", "q=fern&sort=newest&cursor=n1", false],
    ]);
  });
});

describe("searchProfiles", () => {
  it("sends GET /profiles/search unsigned with the query and the sort", async () => {
    const { hub, api } = await signedIn();
    hub.profiles.set(B, {
      account: B,
      handle: "bea",
      display_name: "Bea",
      bio: null,
      created_at: SIGNED_AT,
      updated_at: SIGNED_AT,
      removed_fields: [],
      held_handles: [],
      next_handle_change_at: null,
    });
    expect(await api.searchProfiles("bea", "handle", null)).toEqual({
      ok: true,
      value: {
        profiles: [expect.objectContaining({ account: B, handle: "bea" })],
        nextCursor: null,
      },
    });
    expect(hub.requests.filter((r) => r.path === "/profiles/search")).toEqual([
      { method: "GET", path: "/profiles/search", query: "q=bea&sort=handle", signed: false },
    ]);
  });

  it("maps query_too_short and malformed", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /profiles/search", {
      status: 400,
      body: { type: "about:blank", title: "query_too_short", status: 400, code: "query_too_short" },
    });
    expect(await api.searchProfiles("b", "newest", null)).toEqual({
      ok: false,
      problem: { kind: "query_too_short" },
    });
    hub.queue("GET /profiles/search", {
      status: 400,
      body: { type: "about:blank", title: "malformed", status: 400, code: "malformed" },
    });
    expect(await api.searchProfiles("b", "newest", null)).toEqual({
      ok: false,
      problem: { kind: "search_malformed" },
    });
  });

  it("refuses a malformed shape", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /profiles/search", {
      status: 200,
      body: {
        profiles: [{ account: "not-hex", handle: "x", display_name: "X" }],
        next_cursor: null,
      },
    });
    expect(await api.searchProfiles("xx", "newest", null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    hub.queue("GET /profiles/search", { status: 200, body: null });
    expect(await api.searchProfiles("xx", "newest", null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
  });
});

it("reads what waits, and the statements and the reports about projects and requests to work together", async () => {
  const { hub, api } = await signedIn();
  const lists = ["", "comment_", "story_", "profile_", "organisation_"];
  for (const [route, of] of [
    ["GET /moderation/statements", "statements"],
    ["GET /moderation/reports", "reports"],
  ] as const) {
    const none = Object.fromEntries(lists.map((list) => [`${list}${of}`, []]));
    const body = {
      ...none,
      [`project_${of}`]: [{ project_id: B }],
      [`request_${of}`]: [{ collaboration_request_id: B }],
      [`review_${of}`]: [{ comment_id: B }],
      next_cursor: null,
    };
    hub.queue(route, { status: 200, body });
  }
  hub.queue("GET /moderation/held", { status: 200, body: { held: [{ post_id: B, since: 1 }] } });
  expect(await api.readHeld()).toEqual({ ok: true, value: [{ post_id: B, since: 1 }] });
  // A hub from before the read of what authorities got has no such route.
  hub.queue("GET /moderation/disclosures", { status: 404, body: "" });
  expect(await api.readDisclosures()).toEqual({ ok: true, value: [] });
  expect(await api.readStatements(null)).toMatchObject({
    value: {
      projectStatements: [{ project_id: B }],
      requestStatements: [{ collaboration_request_id: B }],
      reviewStatements: [{ comment_id: B }],
    },
  });
  expect(await api.readReports(null)).toMatchObject({
    value: {
      projectReports: [{ project_id: B }],
      requestReports: [{ collaboration_request_id: B }],
    },
  });
});

it("reads the reports and the statements of a hub from before reports of stories", async () => {
  const { api } = await signedIn();
  const reports = (from: AccountApi) => readReportsPage(from, null, async () => new Map());
  for (const read of [reports, (from: AccountApi) => readStatementsPage(from, null)]) {
    expect(await read(api)).toEqual({
      ok: true,
      value: { items: [], nextCursor: null },
    });
  }
});

it.each([
  ["a profile", "account", "profile_gone"],
  ["an organisation", "organisation_id", "organisation_gone"],
  ["a project", "project_id", "project_gone"],
  ["a request to work together", "collaboration_request_id", "request_gone"],
])(
  "sends a report of %s by its id alone, and none for an id that is not one",
  async (_, member, kind) => {
    const { hub, api } = await signedIn();
    const report = { category: "fraud", ground: "guideline", explanation: "Not them." } as const;
    expect(await api.reportPost({ ...report, [member]: B })).toMatchObject({ ok: true });
    expect(await api.reportPost({ ...report, [member]: "x" })).toEqual({
      ok: false,
      problem: { kind },
    });
    expect(hub.requests.filter(({ path }) => path === "/moderation/reports")).toHaveLength(1);
  },
);

describe("a malformed answer", () => {
  it("makes each post of a page with standings that do not decode unverified", async () => {
    const { hub, api } = await signedIn();
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage({ standings: ["not base64 at all!"] }));
    hub.pages.set(AUTHOR, signedPage({ standings: ["not base64 at all!"] }));
    const unverified = {
      ok: true,
      value: { posts: [{ kind: "unverified", id: expect.any(String) }], nextCursor: null },
    };
    expect(await api.readFeed(null)).toEqual(unverified);
    expect(await api.readPostsOf(AUTHOR, null)).toEqual(unverified);
  });

  it("of the wrong shape is a problem, not a thrown error", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /posts/feed", { status: 200, body: { posts: null, rule: "newest_first" } });
    expect(await api.readFeed(null)).toEqual({ ok: false, problem: { kind: "unexpected" } });
    hub.queue("GET /posts/by-account/{account}", {
      status: 200,
      body: { posts: [{ post: 1 }], directory: null },
    });
    expect(await api.readPostsOf(AUTHOR, null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    hub.queue("GET /comments/mine", { status: 200, body: { comments: [] } });
    expect(await api.readOwnComments(IMAGE_POST_ID, new AbortController().signal)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
  });

  it("about the follow graph is a problem when it names no account or no answer", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/following/{account}", { status: 200, body: { following: "yes" } });
    expect(await api.readFollow(B)).toEqual({ ok: false, problem: { kind: "unexpected" } });
    hub.queue("GET /social/followers", {
      status: 200,
      body: { accounts: [{ account: B }, { account: "not an id" }], next_cursor: null },
    });
    expect(await api.readPeople("followers", null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    expect(await api.readPeople("following", null)).toEqual({
      ok: true,
      value: { accounts: [], nextCursor: null },
    });
    const accounts = [
      { account: B, kind: "project" },
      { account: C, kind: "person" },
    ];
    hub.queue("GET /social/following", { status: 200, body: { accounts, next_cursor: null } });
    expect(await api.readPeople("following", null)).toEqual({
      ok: true,
      value: { accounts: [B, C], pages: new Map([[B, "project"]]), nextCursor: null },
    });
  });

  it("that arrives after a sign-out is not shown", async () => {
    const asked = deferred<void>();
    const statement = deferred<void>();
    const { hub, api, controller } = await signedIn({
      fetch: (hub) => async (input, init) => {
        if (String(input).endsWith("/root-key")) {
          asked.resolve();
          await statement.promise;
        }
        return hub.fetch(input, init);
      },
    });
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set("feed", signedPage());
    const read = api.readFeed(null);
    await asked.promise;
    await controller.signOut();
    statement.resolve();
    await expect(read).resolves.toEqual({ ok: false, problem: { kind: "unexpected" } });
  });
});
