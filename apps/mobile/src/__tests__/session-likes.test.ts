// What the session's account API makes of the hub's answers about likes:
// every answer of each likes route, a malformed answer turned into a
// problem, and ids the hub would refuse never sent.

import { loadCrypto, type WhitespaceCrypto } from "@whitespace/crypto";
import type { SessionState } from "../session/controller";
import { type FakeHub, fakeHub, problem } from "../testing/fakeHub";
import { environmentFor, newDevice, startedController } from "../testing/session";
import { HUB_ROOT_KEY, SIGNED_AT } from "../testing/signedPosts";

const P1 = `01${"1".repeat(64)}`;
const P2 = `01${"2".repeat(64)}`;
const B = "b".repeat(32);
const C = "c".repeat(32);

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

async function signedIn() {
  const hub = fakeHub(crypto, SIGNED_AT);
  const controller = await startedController(
    environmentFor(
      newDevice(),
      { fetch: hub.fetch, hubRootKey: HUB_ROOT_KEY },
      { now: () => SIGNED_AT * 1000 },
    ),
  );
  await controller.create();
  const state: SessionState = controller.getState();
  if (state.status !== "signed_in") throw new Error(`expected signed_in, got ${state.status}`);
  return { hub, api: state.api };
}

const likeRequests = (hub: FakeHub) =>
  hub.requests.filter((request) => request.path.startsWith("/social/post-likes"));

describe("the account's own likes", () => {
  it("reads them for a page of posts in one signed request, by post id", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes", {
      status: 200,
      body: {
        likes: [
          { post_id: P1, liked: true },
          { post_id: P2, liked: false },
        ],
      },
    });
    const answer = await api.readLikes([P1, P2]);
    expect(answer).toEqual({
      ok: true,
      value: new Map([
        [P1, true],
        [P2, false],
      ]),
    });
    expect(likeRequests(hub)).toEqual([
      {
        method: "GET",
        path: "/social/post-likes",
        query: `post_ids=${P1}%2C${P2}`,
        signed: true,
      },
    ]);
  });

  it.each([
    [
      "in another order",
      [
        { post_id: P2, liked: false },
        { post_id: P1, liked: true },
      ],
    ],
    ["with an entry missing", [{ post_id: P1, liked: true }]],
    [
      "with one entry too many",
      [
        { post_id: P1, liked: true },
        { post_id: P2, liked: false },
        { post_id: P2, liked: false },
      ],
    ],
    [
      "with a yes or no that is not one",
      [
        { post_id: P1, liked: "yes" },
        { post_id: P2, liked: false },
      ],
    ],
    ["with a null entry", [null, { post_id: P2, liked: false }]],
  ])("takes an answer %s for no answer", async (_, likes) => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes", { status: 200, body: { likes } });
    expect(await api.readLikes([P1, P2])).toEqual({ ok: false, problem: { kind: "unexpected" } });
  });

  it.each([
    ["no post", []],
    ["51 posts", Array.from({ length: 51 }, () => P1)],
    ["an id that is not a post id", ["p1"]],
  ])("sends nothing for %s", async (_, ids) => {
    const { hub, api } = await signedIn();
    expect(await api.readLikes(ids)).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(likeRequests(hub)).toEqual([]);
  });

  it("reads 50 posts in one request", async () => {
    const { hub, api } = await signedIn();
    const ids = Array.from({ length: 50 }, (_, at) => `01${at.toString(16).padStart(64, "0")}`);
    const answer = await api.readLikes(ids);
    expect(answer.ok && [...answer.value.values()].every((on) => !on)).toBe(true);
    expect(likeRequests(hub)).toHaveLength(1);
  });

  it.each([
    [429, "rate_limited", { kind: "rate_limited" }],
    [401, "wrong_signer", { kind: "device_not_accepted" }],
    [410, "account_deleted", { kind: "account_deleted" }],
    [500, "internal", { kind: "server" }],
  ])("turns a refusal of the read, %i %s, into its problem", async (status, code, expected) => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes", problem(status, code));
    expect(await api.readLikes([P1])).toEqual({ ok: false, problem: expected });
  });

  it("turns a lost answer into the problem of no answer", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes", "lost");
    expect(await api.readLikes([P1])).toEqual({ ok: false, problem: { kind: "unreachable" } });
  });
});

describe("liking and taking back", () => {
  it("likes with a signed PUT and takes back with a signed DELETE", async () => {
    const { hub, api } = await signedIn();
    expect(await api.setLike(P1, true)).toEqual({ ok: true, value: null });
    expect(await api.setLike(P1, false)).toEqual({ ok: true, value: null });
    expect(likeRequests(hub)).toEqual([
      { method: "PUT", path: `/social/post-likes/${P1}`, signed: true },
      { method: "DELETE", path: `/social/post-likes/${P1}`, signed: true },
    ]);
  });

  it.each([
    [404, "post_not_found", { kind: "post_gone" }],
    [429, "rate_limited", { kind: "rate_limited" }],
    [401, "wrong_signer", { kind: "device_not_accepted" }],
    [410, "account_deleted", { kind: "account_deleted" }],
    [400, "malformed", { kind: "refused" }],
    [503, "unavailable", { kind: "server" }],
  ])("turns a refusal of a like, %i %s, into its problem", async (status, code, expected) => {
    const { hub, api } = await signedIn();
    hub.queue("PUT /social/post-likes/{post_id}", problem(status, code));
    expect(await api.setLike(P1, true)).toEqual({ ok: false, problem: expected });
  });

  it("turns a lost answer into the problem of no answer", async () => {
    const { hub, api } = await signedIn();
    hub.queue("DELETE /social/post-likes/{post_id}", "lost");
    expect(await api.setLike(P1, false)).toEqual({ ok: false, problem: { kind: "unreachable" } });
  });

  it("sends nothing for an id that is not a post id", async () => {
    const { hub, api } = await signedIn();
    expect(await api.setLike("p1", true)).toEqual({ ok: false, problem: { kind: "unexpected" } });
    expect(likeRequests(hub)).toEqual([]);
  });
});

describe("the author's list of who likes a post", () => {
  it("reads the total and a page of accounts, and passes the cursor on", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes/{post_id}/likers", {
      status: 200,
      body: { post_id: P1, total: 3, accounts: [{ account: B }, { account: C }], next_cursor: "n" },
    });
    expect(await api.readLikers(P1, null)).toEqual({
      ok: true,
      value: { total: 3, accounts: [B, C], nextCursor: "n" },
    });
    expect(await api.readLikers(P1, "n")).toEqual({
      ok: true,
      value: { total: 0, accounts: [], nextCursor: null },
    });
    expect(likeRequests(hub)).toEqual([
      { method: "GET", path: `/social/post-likes/${P1}/likers`, signed: true },
      { method: "GET", path: `/social/post-likes/${P1}/likers`, query: "cursor=n", signed: true },
    ]);
  });

  it.each([
    ["no hex", "abc"],
    ["66 zeros", "0".repeat(66)],
    ["a hash algorithm the hub does not know", `02${"1".repeat(64)}`],
    ["upper-case digits", `01${"A".repeat(64)}`],
  ])("answers that the post is gone for an id with %s, without a request", async (_, id) => {
    const { hub, api } = await signedIn();
    expect(await api.readLikers(id, null)).toEqual({ ok: true, value: null });
    expect(likeRequests(hub)).toEqual([]);
  });

  it("answers that the post is gone on the hub's 404", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes/{post_id}/likers", problem(404, "post_not_found"));
    expect(await api.readLikers(P1, null)).toEqual({ ok: true, value: null });
  });

  it("reads the number alone for a member of the organisation whose post it is", async () => {
    const { hub, api } = await signedIn();
    const route = "GET /social/post-likes/{post_id}/likers";
    const body = { post_id: P1, total: 3, accounts: [], next_cursor: null };
    hub.queue(route, { status: 200, body }, problem(404, "organisation_not_found"));
    const value = { total: 3, accounts: [], nextCursor: null };
    expect(await api.readLikers(P1, null, B)).toEqual({ ok: true, value });
    expect(likeRequests(hub)).toMatchObject([{ query: `organisation=${B}` }]);
    // They left it.
    expect(await api.readLikers(P1, null, B)).toEqual({ ok: true, value: null });
  });

  it("takes a 404 with another code for a refusal, not for a post that is gone", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes/{post_id}/likers", problem(404, "not_found"));
    expect(await api.readLikers(P1, null)).toEqual({ ok: false, problem: { kind: "refused" } });
  });

  it.each([
    ["another post's list", { post_id: P2, total: 1, accounts: [{ account: B }] }],
    ["a total that is not a whole number", { post_id: P1, total: 1.5, accounts: [] }],
    ["a total below zero", { post_id: P1, total: -1, accounts: [] }],
    ["a total that is missing", { post_id: P1, accounts: [] }],
    ["an account that is not an id", { post_id: P1, total: 1, accounts: [{ account: "b" }] }],
  ])("takes %s for no answer", async (_, body) => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes/{post_id}/likers", { status: 200, body });
    expect(await api.readLikers(P1, null)).toEqual({ ok: false, problem: { kind: "unexpected" } });
  });

  it.each([
    [429, "rate_limited", { kind: "rate_limited" }],
    [401, "wrong_signer", { kind: "device_not_accepted" }],
    [410, "account_deleted", { kind: "account_deleted" }],
    [400, "invalid_cursor", { kind: "refused" }],
  ])("turns a refusal, %i %s, into its problem", async (status, code, expected) => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/post-likes/{post_id}/likers", problem(status, code));
    expect(await api.readLikers(P1, null)).toEqual({ ok: false, problem: expected });
  });
});

describe("the likes of stories", () => {
  it("reads the liked stories in pages, naming none", async () => {
    const { hub, api } = await signedIn();
    hub.queue("GET /social/story-likes", {
      status: 200,
      body: { story_ids: [P1, P2], next_cursor: "n" },
    });
    expect(await api.readLikedStories("m")).toEqual({
      ok: true,
      value: { ids: [P1, P2], nextCursor: "n" },
    });
    hub.queue("GET /social/story-likes", { status: 200, body: { story_ids: ["s1"] } });
    expect(await api.readLikedStories(null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    expect(hub.requests.filter(({ path }) => path === "/social/story-likes")).toEqual([
      { method: "GET", path: "/social/story-likes", query: "cursor=m", signed: true },
      { method: "GET", path: "/social/story-likes", signed: true },
    ]);
  });

  it("likes and takes back with signed requests, and says when the story is gone", async () => {
    const { hub, api } = await signedIn();
    hub.queue("PUT /social/story-likes/{post_id}", {
      status: 200,
      body: { story_id: P1, liked: true },
    });
    expect(await api.setStoryLike(P1, true)).toEqual({ ok: true, value: null });
    hub.queue("DELETE /social/story-likes/{post_id}", { status: 204, body: null });
    expect(await api.setStoryLike(P1, false)).toEqual({ ok: true, value: null });
    hub.queue("PUT /social/story-likes/{post_id}", problem(404, "story_not_found"));
    expect(await api.setStoryLike(P1, true)).toEqual({
      ok: false,
      problem: { kind: "story_gone" },
    });
    expect(hub.requests.slice(-3).map(({ method, signed }) => [method, signed])).toEqual([
      ["PUT", true],
      ["DELETE", true],
      ["PUT", true],
    ]);
  });

  it("reads who likes an own story, and answers null once it ended", async () => {
    const { hub, api } = await signedIn();
    const route = "GET /social/story-likes/{post_id}/likers";
    hub.queue(route, {
      status: 200,
      body: { story_id: P1, total: 1, accounts: [{ account: B }] },
    });
    expect(await api.readStoryLikers(P1, null)).toEqual({
      ok: true,
      value: { total: 1, accounts: [B], nextCursor: null },
    });
    hub.queue(route, { status: 200, body: { story_id: P2, total: 0, accounts: [] } });
    expect(await api.readStoryLikers(P1, null)).toEqual({
      ok: false,
      problem: { kind: "unexpected" },
    });
    hub.queue(route, problem(404, "story_not_found"));
    expect(await api.readStoryLikers(P1, null)).toEqual({ ok: true, value: null });
  });

  it("reads how many like a story of an organisation, and null for whoever is no member", async () => {
    const { hub, api } = await signedIn();
    const route = "GET /social/story-likes/{post_id}/likers";
    const body = { story_id: P1, total: 3, accounts: [] };
    hub.queue(route, { status: 200, body }, problem(404, "organisation_not_found"));
    expect(await api.readStoryLikers(P1, null, B)).toMatchObject({ value: { total: 3 } });
    expect(hub.requests.at(-1)).toMatchObject({ query: `organisation=${B}`, signed: true });
    expect(await api.readStoryLikers(P1, null, B)).toEqual({ ok: true, value: null });
  });
});
