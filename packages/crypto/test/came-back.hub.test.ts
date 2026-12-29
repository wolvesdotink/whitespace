// What others see of somebody who came back by mail, against the real hub:
// what they published before and after reads with the mark. What a conversation
// does is in messages.hub.test.ts. And what the devices from before read of
// their own end.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  blockDevice,
  finalizeAccount,
  fromHex,
  loadCrypto,
  loadRootKey,
  loadSession,
  MemorySecretStore,
  publishStory,
  readAccountRecord,
  readAccountStories,
  readCameBack,
  readPost,
  readPostComments,
  readReplacements,
  type SecretStore,
  StaffClient,
  sendComment,
  signInWithPhrase,
  systemClock,
  toHex,
  type UnixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, clientOf, newAccount } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";
import { done, until, WayBack } from "./wayBack.ts";

const wayBack = new WayBack();
let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({ env: { ...wayBack.env, WS_TEST_HUB_REVIEWER: "pass" } });
});

afterAll(async () => {
  await stopAllHubs();
  wayBack.remove();
});

/** Publishes a post, a comment under it and a story, and answers the post's id. */
async function publish({ session, client }: Account, text: string): Promise<string> {
  const says = { language: "en", createdAt: systemClock() };
  const post = session.signPost({ blocks: [{ kind: "text", text }], language: "en" }, says);
  const path = { post_id: post.postIdText };
  done(await client.put("/posts/{post_id}", { path, body: post.body }));
  const comment = session.signComment(fromHex(post.postIdText), text, says);
  expect(await sendComment({ client, comment })).toMatchObject({ ok: true });
  expect(await publishStory({ client, story: session.signStory(text, says) })).toEqual({
    ok: true,
  });
  return post.postIdText;
}

/** The marks that `viewer` gets with the posts `ids`, their comments and all stories. */
async function marks(viewer: ViewerState, account: string, ids: readonly string[]) {
  const reader = { client: createApiClient({ baseUrl: hub.url }), viewer };
  const shown = { ...reader, cameBack: "shown" } as const;
  const found: (UnixSeconds | null)[] = [];
  for (const postId of ids) {
    const read = await readPost({ ...shown, postId });
    if (read.kind !== "verified") throw new Error(read.kind);
    found.push(read.post.cameBackAt);
    const comment = await until(async () => {
      const page = await readPostComments({ ...shown, postId });
      if (!page.ok || page.failed > 0) throw new Error("no comment that verifies");
      return page.comments[0]?.comment;
    });
    found.push(comment.cameBackAt);
  }
  const stories = await readAccountStories({ ...shown, account });
  if (!stories.ok || stories.failed > 0) throw new Error("no story that verifies");
  expect(stories.stories).toHaveLength(ids.length);
  return [...found, ...stories.stories.map(({ story }) => story.cameBackAt)];
}

/** The marks that staff get with the same post, its comment and its author's one story, each with a viewer of `viewerOf`. */
async function staffMarks(viewerOf: () => ViewerState, author: string, postId: string) {
  const directory = createApiClient({ baseUrl: hub.url });
  const read = async (path: string) => (await fetch(hub.url + path)).json();
  const post = await read(`/posts/${postId}`);
  const { comments, directory: writers } = await read(`/comments/by-post/${postId}`);
  const { stories, directory: tellers } = await read(`/stories/by-account/${author}`);
  // The hub keeps no case here. Each part of one is what the public read of it says.
  const [comment, story] = [comments[0], stories[0]];
  const parts: Record<string, object> = {
    post: { ...post, record: post.publication },
    comment: { ...comment, directory: writers },
    story: { ...story, record: story.publication, directory: tellers },
  };
  const staff = new StaffClient({
    baseUrl: "https://hub.test",
    signer: crypto
      .generateStaffKey()
      .staffSigner({ hubRootKey: hub.rootKey, staffId: "0e".repeat(16) }),
    fetch: async (url) => {
      const part = /cases\/[0-9a-f]+\/(\w+)$/.exec(url)?.[1] ?? "";
      return Response.json(part === "" ? post : { state: "shown", delisted: [], ...parts[part] });
    },
  });
  const reads = () => ({
    ...{ caseId: "9a".repeat(16), postId, author, directory },
    viewer: viewerOf(),
  });
  const { comment_id: commentId } = comment;
  const [candidate, one, said, told] = await Promise.all([
    staff.candidate(reads()),
    staff.casePost(reads()),
    staff.caseComment({ ...reads(), commentId, writer: author }),
    staff.caseStory({ ...reads(), storyId: story.story_id }),
  ]);
  return [
    candidate.read.kind === "verified" && candidate.read.post.cameBackAt,
    one.read.kind === "verified" && one.read.post.cameBackAt,
    said.ok && said.comment?.comment.cameBackAt,
    told.ok && told.story?.cameBackAt,
  ];
}

test("what somebody published before and after they came back by mail reads with the mark", async () => {
  const store = new MemorySecretStore();
  const old = await newAccount(crypto, hub, store);
  const lost = await loadRootKey(crypto, store);
  if (lost === null) throw new Error("no root key");
  const account = old.session.accountText;
  const before = await publish(old, "Before.");
  const knew = crypto.createViewerState(hub.rootKey);
  expect(await marks(knew, account, [before])).toEqual([null, null, null]);

  const { device, signedAt } = await wayBack.comeBack(crypto, hub, old, lost);
  await expect(publish(old, "From the old device.")).rejects.toMatchObject({ status: 401 });
  const after = await publish(device, "After.");

  const client = createApiClient({ baseUrl: hub.url });
  for (const viewer of [knew, crypto.createViewerState(hub.rootKey)]) {
    // The second time, the viewer has the new key already.
    for (const _ of [1, 2]) {
      const all = await marks(viewer, account, [before, after]);
      expect(all).toEqual(Array(6).fill(signedAt));
    }
    expect(await staffMarks(() => viewer, account, after)).toEqual(Array(4).fill(signedAt));
    expect(await readCameBack(client, viewer, account)).toBe(signedAt);
    expect(await readPost({ client, viewer, postId: after })).toMatchObject({ kind: "unverified" });
  }
  // A case is often the first that staff read of an account.
  const fresh = () => crypto.createViewerState(hub.rootKey);
  expect(await staffMarks(fresh, account, after)).toEqual(Array(4).fill(signedAt));
});

test("a device reads that the way back itself ended it, and not where another device blocked it before", async () => {
  const options = (store: SecretStore, fetch?: FetchFunction) => ({
    ...{ baseUrl: hub.url, hubRootKey: hub.rootKey, store, allowCleartextSigning: true },
    ...(fetch !== undefined && { fetch }),
  });
  const [phone, tablet, laptop] = [1, 2, 3].map(() => new MemorySecretStore());
  if (!phone || !tablet || !laptop) throw new Error("no stores");
  const old = await newAccount(crypto, hub, phone);
  const [record, lost] = [await readAccountRecord(phone), await loadRootKey(crypto, phone)];
  if (record === null || lost === null) throw new Error("no account");
  await finalizeAccount(crypto, phone, hub.rootKey, record);
  const signIn = async (store: SecretStore) => {
    const made = await signInWithPhrase(crypto, { ...options(store), phrase: lost.phrase() });
    if (!made.ok) throw new Error(made.step);
    await finalizeAccount(crypto, store, hub.rootKey, made.record);
    const session = await loadSession(crypto, store, hub.rootKey);
    if (session === null) throw new Error("no session");
    return { session, client: clientOf(hub, session) };
  };
  const [second, third] = [await signIn(tablet), await signIn(laptop)];
  // The phone is not new, so its block counts at once. The one of the laptop waits.
  const device = ({ session }: Account) => toHex(session.deviceKeyId);
  const block = (by: SecretStore, whom: Account) =>
    blockDevice(crypto, { ...options(by), rootKey: lost, device: device(whom) });
  expect(await block(phone, second)).toMatchObject({ endedAt: expect.any(Number) });
  // The phone puts the address in place, which a blocked device cannot.
  let paused = "";
  const { signedAt } = await wayBack.comeBack(crypto, hub, old, lost, async () => {
    expect(await block(laptop, old)).toMatchObject({ dueAt: expect.any(Number) });
    // What the phone signed, and the laptop sends for it.
    paused = await publish({ session: old.session, client: third.client }, "While it waits.");
  });

  const { accountText: account } = old.session;
  expect(await marks(crypto.createViewerState(hub.rootKey), account, [paused])).toEqual(
    Array(3).fill(signedAt),
  );
  const known = { ok: true, changes: 0, kept: [], endedAt: null, recoveredAt: signedAt };
  expect(await readReplacements(crypto, options(phone))).toEqual(known);
  expect(await readReplacements(crypto, options(tablet))).toEqual(known);
  const ended = { ...known, endedByWayBack: true };
  expect(await readReplacements(crypto, options(laptop))).toEqual(ended);
  // Nobody knows it without an answer about this very device.
  const cases: [SecretStore, () => Promise<Response>][] = [
    [laptop, () => Promise.reject(new TypeError("no network"))],
    [laptop, async () => Response.json({ answer: "AAAA" })],
    [phone, () => fetch(`${hub.url}/directory/key-standings/${device(third)}`)],
  ];
  for (const [store, answer] of cases) {
    const other: FetchFunction = (url, init) =>
      url.includes("/key-standings/") ? answer() : fetch(url, init);
    expect(await readReplacements(crypto, options(store, other))).toEqual(known);
  }
});
