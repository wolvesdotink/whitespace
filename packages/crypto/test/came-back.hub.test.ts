// What others see of somebody who came back by mail, against the real hub:
// what they published before and after reads with the mark, and nobody writes
// to their new device.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createApiClient } from "@whitespace/api-client";
import {
  fromBase64,
  fromHex,
  loadCrypto,
  loadRootKey,
  MemoryMessageStore,
  MemorySecretStore,
  Messages,
  type NewRecoveryConsent,
  publishStory,
  type RootKey,
  readAccountStories,
  readCameBack,
  readPost,
  readPostComments,
  StaffClient,
  sendComment,
  systemClock,
  toBase64Url,
  type UnixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, clientOf, newAccount } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

const folder = mkdtempSync(join(tmpdir(), "ws-mails-"));
const mails = join(folder, "mails");
const ADDRESS = "mira@mail.example";

let hub: TestHub;
let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
  hub = await startHub({
    env: {
      WS_TEST_HUB_MAILS: mails,
      WS_TEST_HUB_WAY_BACK_OPENS: "yes",
      WS_TEST_HUB_REVIEWER: "pass",
    },
  });
});

afterAll(async () => {
  await stopAllHubs();
  rmSync(folder, { recursive: true });
});

function done<T>(answer: { ok: true; data: T } | { ok: false; error: Error }): T {
  if (!answer.ok) throw answer.error;
  return answer.data;
}

/** Asks `read` until it has an answer. Jest ends a test that never gets one. */
async function until<T>(read: () => Promise<T | undefined>): Promise<T> {
  for (;;) {
    const found = await read();
    if (found !== undefined) return found;
    // check-allow(test-clock): it asks again until the hub has done its work.
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/** The code in the mail with a code that came as number `count`. */
const code = (count: number) =>
  until(async () => {
    const lines = readFileSync(mails, { encoding: "utf8", flag: "a+" }).split("\n");
    const texts = lines.filter(Boolean).map((line) => String(JSON.parse(line).text));
    return texts.flatMap((text) => /\b\d{8}\b/.exec(text)?.[0] ?? [])[count - 1];
  });

/** The first consent of `root`: that the mail of `ADDRESS` opens the way back. */
function consent(root: RootKey, account: Uint8Array): NewRecoveryConsent {
  const before = crypto.noRecoveryConsent(account, hub.rootKey);
  const address = { text: ADDRESS, wayBack: true };
  return root.signRecoveryConsent({ before, address, signedAt: systemClock() });
}

const sent = ({ envelope, salt }: NewRecoveryConsent) => ({
  consent: toBase64Url(envelope),
  salt: toBase64Url(salt ?? new Uint8Array()),
});

/** Gives the account of `old` a new root key by mail. Answers its new device, and the date it signed. */
async function comeBack(old: Account, lost: RootKey) {
  const { account, accountText } = old.session;
  const path = { account: accountText };
  const wanted = { address: ADDRESS, language: "en" as const };
  done(await old.client.post("/identity/email/codes", { body: wanted }));
  const given = { ...sent(consent(lost, account)), code: await code(1) };
  done(await old.client.put("/identity/email", { body: given }));

  done(
    await createApiClient({ baseUrl: hub.url }).post("/identity/email-requests", { body: wanted }),
  );
  const session = crypto.generateSession(account, hub.rootKey);
  const client = clientOf(hub, session);
  const begins = {
    address: ADDRESS,
    code: await code(2),
    device_key: toBase64Url(session.deviceKey),
  };
  done(await client.put("/identity/accounts/{account}/recovery", { path, body: begins }));
  const { to_sign } = done(await client.get("/identity/accounts/{account}/recovery", { path }));
  if (!to_sign) throw new Error("the way back is not open");
  done(await client.post("/identity/accounts/{account}/recovery/codes", { path }));
  const root = crypto.generateRootKey();
  const signedAt = systemClock();
  const recovery = root.recover({
    account,
    hubRootKey: hub.rootKey,
    oldRootKey: lost.verifyingKey,
    previous: null,
    end: to_sign.devices.map(fromHex),
    consent: fromBase64(to_sign.consent),
    signedAt,
  });
  const says = sent(consent(root, account));
  const body = {
    code: await code(3),
    recovery: toBase64Url(recovery),
    certificate: toBase64Url(root.certifyDevice(account, session.deviceKey, systemClock())),
    email_consent: says.consent,
    email_salt: says.salt,
  };
  const finish = "/identity/accounts/{account}/recovery/finish";
  done(await client.post(finish, { path, body }));
  return { device: { session, client }, signedAt };
}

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

test("what somebody published before and after they came back by mail reads with the mark, and nobody writes to their new device", async () => {
  const store = new MemorySecretStore();
  const old = await newAccount(crypto, hub, store);
  const lost = await loadRootKey(crypto, store);
  if (lost === null) throw new Error("no root key");
  const account = old.session.accountText;
  const before = await publish(old, "Before.");
  const knew = crypto.createViewerState(hub.rootKey);
  expect(await marks(knew, account, [before])).toEqual([null, null, null]);

  const { device, signedAt } = await comeBack(old, lost);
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

  // The new device can be reached, so only its root key keeps the others away.
  const open = async ({ session, client }: Account, viewer: ViewerState) =>
    Messages.open({
      ...{ crypto, client, session, viewer, clock: systemClock },
      ...{ fetch: globalThis.fetch, store: new MemoryMessageStore() },
    });
  const [alice, bob] = [await newAccount(crypto, hub), await newAccount(crypto, hub)];
  for (const one of [device, bob]) {
    expect(await (await open(one, crypto.createViewerState(hub.rootKey))).sync()).toBeNull();
  }
  const messages = await open(alice, knew);
  const refused = { code: "root_key_recovered" };
  await expect(messages.start(account)).rejects.toMatchObject(refused);
  const others = [bob.session.accountText, account];
  await expect(messages.startGroup(others, null)).rejects.toMatchObject(refused);
  expect(messages.conversations).toEqual([]);
});
