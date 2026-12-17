// What the session's account API makes of the hub's answers about posts
// and profiles: each post verified against its author's root key, the own
// key never taken from the hub, profiles checked against what was asked,
// and a malformed answer turned into a problem. The hub in memory serves
// posts signed from test seeds, as they are or changed, so it can lie.

import * as core from "@whitespace/crypto";
import { loadCrypto, type WhitespaceCrypto } from "@whitespace/crypto";
import type { SessionState } from "../session/controller";
import { PUBLISH_TIMEOUT_MS, REQUEST_TIMEOUT_MS, timedFetch } from "../session/transport";
import { storesFor } from "../state/accountStores";
import { DraftStore } from "../state/draft";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { deferred } from "../testing/memoryApi";
import {
  type EnvironmentExtras,
  environmentFor,
  newDevice,
  startedController,
} from "../testing/session";
import {
  AUTHOR,
  HUB_ROOT_KEY,
  IMAGE_ALT,
  IMAGE_POST_ID,
  IMAGE_TEXT,
  REVOKED_POST_ID,
  ROOT_KEY_STATEMENT,
  SIGNED_AT,
  signedPage,
  TEXT,
} from "../testing/signedPosts";

const B = "b".repeat(32);
const C = "c".repeat(32);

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

describe("posts that claim the own account", () => {
  it("never take the own root key from the hub, so a key the hub made up verifies nothing", async () => {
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
    expect(rootKeyRequests(hub, AUTHOR)).toBe(0);
  });
});

describe("reading one of the own posts by its id", () => {
  const id = () => signedPage().posts[0]?.post_id ?? "";

  it("answers that the hub has none when it says so", async () => {
    const { hub, api } = await signedIn({ own: AUTHOR });
    expect(await api.readOwnPost(id())).toEqual({ ok: true, value: null });
    expect(hub.requests.filter((r) => r.path === `/posts/${id()}`)).toEqual([
      { method: "GET", path: `/posts/${id()}`, signed: false },
    ]);
  });

  it("takes a 404 with another code for a problem, not for an answer that the hub has none", async () => {
    // A 404 from a proxy or from a hub that does not know the route says
    // nothing about the post.
    const { hub, api } = await signedIn({ own: AUTHOR });
    hub.queue(`GET /posts/{post_id}`, problem(404, "not_found"));
    expect(await api.readOwnPost(id())).toEqual({ ok: false, problem: { kind: "refused" } });
  });

  it("takes a post that does not verify against the own key for a problem, not for the post", async () => {
    // The hub serves the fixture's post under the own account id, signed
    // by a root key that is not this device's.
    const { hub, api } = await signedIn({ own: AUTHOR });
    hub.rootKeys.set(AUTHOR, ROOT_KEY_STATEMENT);
    hub.pages.set(AUTHOR, signedPage());
    expect(await api.readOwnPost(id())).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(rootKeyRequests(hub, AUTHOR)).toBe(0);
  });

  it("says why when the read fails", async () => {
    const { hub, api } = await signedIn({ own: AUTHOR });
    hub.queue(`GET /posts/{post_id}`, problem(429, "rate_limited"));
    expect(await api.readOwnPost(id())).toMatchObject({
      ok: false,
      problem: { kind: "rate_limited" },
    });
  });
});

describe("publishing a post", () => {
  /**
   * The fake hub behind the app's time limits, with a hub that answers a
   * publication after `delay` milliseconds, or never for `null`.
   */
  const slowPublication =
    (delay: number | null) =>
    (hub: FakeHub): FakeHub["fetch"] =>
      timedFetch(undefined, (input, init) => {
        if ((init.method ?? "GET").toUpperCase() !== "PUT" || !input.includes("/posts/")) {
          return hub.fetch(input, init);
        }
        return new Promise((resolve, reject) => {
          const abort = () => reject(new DOMException("The operation was aborted.", "AbortError"));
          init.signal?.addEventListener("abort", abort);
          if (delay !== null) {
            // check-allow(test-clock): the fake hub answers late; each test advances jest's fake timers.
            setTimeout(
              () => resolve(new Response("{}", { status: 201, headers: JSON_TYPE })),
              delay,
            );
          }
        });
      });
  const JSON_TYPE = { "Content-Type": "application/json" };

  afterEach(() => {
    jest.useRealTimers();
  });

  it("waits longer than the hub's own limit for its answer, and says it is sending meanwhile", async () => {
    const { api } = await signedIn({ fetch: slowPublication(30_000) });
    jest.useFakeTimers();
    const draft = new DraftStore(api, () => {});
    draft.setText("Slow but stored");
    const sent = draft.send(null);
    await jest.advanceTimersByTimeAsync(REQUEST_TIMEOUT_MS);
    expect(draft.getSnapshot().sending.kind).toBe("sending");
    await jest.advanceTimersByTimeAsync(30_000 - REQUEST_TIMEOUT_MS);
    expect(await sent).toBe(true);
    expect(draft.getSnapshot().sending).toEqual({ kind: "published" });
  });

  it("takes the answer for lost when none came within 35 seconds", async () => {
    const { api } = await signedIn({ fetch: slowPublication(null) });
    jest.useFakeTimers();
    const draft = new DraftStore(api, () => {});
    draft.setText("Never answered");
    const sent = draft.send(null);
    await jest.advanceTimersByTimeAsync(PUBLISH_TIMEOUT_MS - 1);
    expect(draft.getSnapshot().sending.kind).toBe("sending");
    await jest.advanceTimersByTimeAsync(1);
    expect(await sent).toBe(false);
    expect(draft.getSnapshot()).toMatchObject({
      text: "Never answered",
      sending: { kind: "unknown", problem: { kind: "unreachable" } },
    });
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
    hub.queue("GET /profiles/by-account/{account}", { status: 200, body: profile(B, "bea") });
    const { feed } = storesFor(api);
    await feed.load();
    expect(feed.getSnapshot().items).toEqual([
      expect.objectContaining({
        post: expect.objectContaining({ kind: "text", author: AUTHOR }),
        byline: { kind: "unknown" },
      }),
    ]);
  });
});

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
