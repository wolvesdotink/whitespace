// Staff requests against the real hub: the first owner of the hub's setting
// enrols a moderator, who is staff but not an owner, and the log shows it;
// the moderator reads the queue, the case a report opened and its post, and decides it;
// and the comment a comment's case names, verified as the case's.

import { ApiProblem, createApiClient } from "@whitespace/api-client";
import {
  createAccount,
  deleteComment,
  fromHex,
  loadCrypto,
  MemorySecretStore,
  StaffClient,
  sendComment,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs } from "./hub.ts";

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

afterAll(async () => {
  await stopAllHubs();
});

test("the first owner enrols a moderator, who reads their roles, is refused an owner's route, and shows in the log", async () => {
  const ownerKey = crypto.generateStaffKey();
  const hub = await startHub({ env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText } });
  const owner = hub.firstOwner;
  if (owner === null) throw new Error("the hub enrolled no first owner");
  const client = (key: typeof ownerKey, staffId: string) =>
    new StaffClient({
      baseUrl: hub.url,
      signer: key.staffSigner({ hubRootKey: hub.rootKey, staffId }),
      allowCleartextSigning: true,
    });
  const owners = client(ownerKey, owner);

  const me = await owners.me();
  if (!me.ok) throw new Error(me.error.message);
  expect(me.data).toMatchObject({ staff: owner, roles: ["owner"] });

  // A restored key signs as the key it was exported from.
  const stored = crypto.generateStaffKey();
  const moderatorKey = crypto.restoreStaffKey(stored.exportForDeviceStorage());
  const enrolled = await owners.enrol(stored.verifyingKeyText, ["moderator"]);
  if (!enrolled.ok) throw new Error(enrolled.error.message);
  const moderator = enrolled.data.staff;
  const moderators = client(moderatorKey, moderator);
  const listed = await owners.members();
  if (!listed.ok) throw new Error(listed.error.message);
  expect(listed.data.members.find((member) => member.staff === moderator)?.keys).toMatchObject([
    { key_id: crypto.staffKeyIdText(stored.verifyingKeyText) },
  ]);

  const seen = await moderators.me();
  if (!seen.ok) throw new Error(seen.error.message);
  expect(seen.data).toEqual({ staff: moderator, roles: ["moderator"], permissions: ["moderate"] });
  const refused = await moderators.members();
  expect(refused.ok).toBe(false);
  if (refused.ok) return;
  expect(refused.error).toBeInstanceOf(ApiProblem);
  expect(refused.error).toMatchObject({ status: 403 });
  expect(refused.error instanceof ApiProblem && refused.error.is("missing_permission")).toBe(true);

  const log = await owners.log();
  if (!log.ok) throw new Error(log.error.message);
  expect(
    log.data.entries.map(({ action, actor, resource }) => ({ action, actor, resource })),
  ).toEqual([
    { action: "enrol_member", actor: owner, resource: moderator },
    { action: "enrol_first_owner", actor: null, resource: owner },
  ]);
});

test("an owner, who may moderate, reads the queue, the case a report opened and its post verified, and decides the case", async () => {
  const ownerKey = crypto.generateStaffKey();
  const hub = await startHub({ env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText } });
  const owner = hub.firstOwner;
  if (owner === null) throw new Error("the hub enrolled no first owner");
  const owners = new StaffClient({
    baseUrl: hub.url,
    signer: ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: owner }),
    allowCleartextSigning: true,
  });
  const account = async () => {
    const made = await createAccount(crypto, {
      baseUrl: hub.url,
      hubRootKey: hub.rootKey,
      store: new MemorySecretStore(),
      allowCleartextSigning: true,
    });
    if (!made.ok) throw new Error(`${made.step}: ${made.error.message}`);
    return made;
  };
  const author = await account();
  const post = author.session.signPost(
    { blocks: [{ kind: "text", text: "A post to report." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await author.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: { ...post.body, topic: "music" },
  });
  if (!published.ok) throw new Error(published.error.message);
  const reporter = await account();
  const contact = { name: "A. Reporter", email: "reporter@example.org" };
  const report = await reporter.client.post("/moderation/reports", {
    body: {
      post_id: post.postIdText,
      category: "other",
      ground: "illegal",
      explanation: "Calls for violence against a group.",
      good_faith: true,
      ...contact,
    },
  });
  if (!report.ok) throw new Error(report.error.message);

  const queue = await owners.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const content = { kind: "post", author: author.session.accountText, post_id: post.postIdText };
  expect(queue.data).toMatchObject({
    cases: [{ content, report_count: 1, illegal: true }],
    next_cursor: null,
  });
  const caseId = queue.data.cases[0]?.case_id ?? "";
  const read = await owners.readCase(caseId);
  if (!read.ok) throw new Error(read.error.message);
  expect(read.data).toMatchObject({ case_id: caseId, content, state: "open", decision: null });
  expect(read.data.reports).toEqual([
    {
      report_id: report.data.report_id,
      received_at: report.data.received_at,
      category: "other",
      ground: "illegal",
      explanation: "Calls for violence against a group.",
      contact,
      without_account: false,
      reporter_record: { reports: 0, unfounded: 0, measures: ["counted"] },
    },
  ]);
  const log = await owners.log();
  if (!log.ok) throw new Error(log.error.message);
  expect(log.data.entries[0]).toMatchObject({
    action: "case_read",
    actor: owner,
    resource: caseId,
  });

  const readAs = (author: string, staff = owners) =>
    staff.casePost({
      caseId,
      postId: post.postIdText,
      author,
      viewer: crypto.createViewerState(hub.rootKey),
      directory: createApiClient({ baseUrl: hub.url }),
    });
  const shown = await readAs(content.author);
  if (shown.read.kind !== "verified") throw new Error(`the post read as ${shown.read.kind}`);
  const text = shown.read.post.blocks.map((block) => block.text);
  expect([shown.state, shown.topic, text]).toEqual(["published", "music", ["A post to report."]]);
  expect("markedAsAd" in shown).toBe(false);
  const marking = new StaffClient({
    baseUrl: hub.url,
    signer: ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: owner }),
    allowCleartextSigning: true,
    fetch: async (url, init) =>
      Response.json({ ...(await (await fetch(url, init)).json()), marked_as_ad: true }),
  });
  expect((await readAs(content.author, marking)).markedAsAd).toBe(true);
  // The hub's refusal of an image is an answer with its status.
  expect((await owners.caseImage(caseId, post.postIdText)).status).toBe(404);
  expect((await owners.caseMessagePhoto(caseId, "0".repeat(32))).status).toBe(404);
  // The same answer, read for a case that names another author, shows no post.
  expect(await readAs(reporter.session.accountText)).toEqual({
    state: "published",
    read: { kind: "unverified" },
    recordings: new Map(),
  });
  const deleted = await author.client.delete("/posts/{post_id}", {
    path: { post_id: post.postIdText },
  });
  if (!deleted.ok) throw new Error(deleted.error.message);
  // The hub keeps a reported post for the case.
  expect(await readAs(content.author)).toMatchObject({
    state: "deleted",
    read: { kind: "verified" },
  });

  // The moderator decides the case, and the case shows the decision.
  const decision = { outcome: "no_action", explanation: "Nothing here breaks a rule." } as const;
  const decided = await owners.decide(caseId, decision);
  if (!decided.ok) throw new Error(decided.error.message);
  expect(decided.data).toMatchObject({ ...decision, staff: owner, withheld: false });
  const closed = await owners.readCase(caseId);
  if (!closed.ok) throw new Error(closed.error.message);
  expect(closed.data).toMatchObject({ state: "closed", decision: decided.data });
});

test("a moderator reads the comment a case names, verified as the case's writer's, until it is gone", async () => {
  const ownerKey = crypto.generateStaffKey();
  const hub = await startHub({
    env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText, WS_TEST_HUB_REVIEWER: "pass" },
  });
  const owner = hub.firstOwner;
  if (owner === null) throw new Error("the hub enrolled no first owner");
  const owners = new StaffClient({
    baseUrl: hub.url,
    signer: ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: owner }),
    allowCleartextSigning: true,
  });
  const account = async () => {
    const made = await createAccount(crypto, {
      baseUrl: hub.url,
      hubRootKey: hub.rootKey,
      store: new MemorySecretStore(),
      allowCleartextSigning: true,
    });
    if (!made.ok) throw new Error(`${made.step}: ${made.error.message}`);
    return made;
  };
  const author = await account();
  const post = author.session.signPost(
    { blocks: [{ kind: "text", text: "A post with a reply." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await author.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  if (!published.ok) throw new Error(published.error.message);
  const writer = await account();
  const comment = writer.session.signComment(fromHex(post.postIdText), "A rude reply.", {
    language: "en",
    createdAt: systemClock(),
  });
  if (!(await sendComment({ client: writer.client, comment })).ok) throw new Error("not sent");
  const reporter = await account();
  const body = {
    post_id: post.postIdText,
    comment_id: comment.commentIdText,
    category: "harassment",
    ground: "guideline",
    explanation: "The reply insults the author.",
  } as const;
  // The hub takes the report once the stand-in reviewer has published the comment.
  let tries = 0;
  while (!(await reporter.client.post("/moderation/reports", { body })).ok) {
    if (++tries > 100) throw new Error("the comment was not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const queue = await owners.cases();
  const caseId = (queue.ok && queue.data.cases[0]?.case_id) || "";

  const read = (writerText: string) =>
    owners.caseComment({
      caseId,
      postId: post.postIdText,
      commentId: comment.commentIdText,
      writer: writerText,
      viewer: crypto.createViewerState(hub.rootKey),
      directory: createApiClient({ baseUrl: hub.url }),
    });
  const asWriter = await read(writer.session.accountText);
  expect(
    asWriter.ok && [asWriter.state, asWriter.comment?.comment.text, asWriter.comment?.publishedAt],
  ).toEqual(["published", "A rude reply.", expect.any(Number)]);
  // The same answer, read for a case that names another writer, shows no text.
  expect(await read(author.session.accountText)).toEqual({
    ok: true,
    state: "published",
    comment: null,
    reason: null,
  });
  const log = await owners.log();
  expect(log.ok && log.data.entries[0]).toMatchObject({ action: "case_read", resource: caseId });

  await deleteComment({ client: writer.client, commentId: comment.commentIdText });
  expect(await read(writer.session.accountText)).toMatchObject({
    state: "deleted",
    comment: { comment: { text: "A rude reply." } },
  });
});

test("the writer appeals a rephrase comment, a moderator reads the reason and upholds the appeal, and the comment is published", async () => {
  const ownerKey = crypto.generateStaffKey();
  const hub = await startHub({
    env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText, WS_TEST_HUB_REVIEWER: "rephrase" },
  });
  const owner = hub.firstOwner;
  if (owner === null) throw new Error("the hub enrolled no first owner");
  const owners = new StaffClient({
    baseUrl: hub.url,
    signer: ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: owner }),
    allowCleartextSigning: true,
  });
  const account = async () => {
    const made = await createAccount(crypto, {
      baseUrl: hub.url,
      hubRootKey: hub.rootKey,
      store: new MemorySecretStore(),
      allowCleartextSigning: true,
    });
    if (!made.ok) throw new Error(`${made.step}: ${made.error.message}`);
    return made;
  };
  const author = await account();
  const post = author.session.signPost(
    { blocks: [{ kind: "text", text: "A post with a reply." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await author.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  if (!published.ok) throw new Error(published.error.message);
  const writer = await account();
  const comment = writer.session.signComment(fromHex(post.postIdText), "A fair reply.", {
    language: "en",
    createdAt: systemClock(),
  });
  if (!(await sendComment({ client: writer.client, comment })).ok) throw new Error("not sent");
  // The rephrase reviewer sends the comment back; wait for it.
  let tries = 0;
  let caseId = "";
  while (caseId === "") {
    const appeal = await writer.client.post("/moderation/appeals", {
      body: { comment_id: comment.commentIdText },
    });
    if (appeal.ok) {
      caseId = appeal.data.case_id;
    } else if (++tries > 100) {
      throw new Error("the comment was not sent back by the reviewer");
    } else {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  }

  // The moderator reads the case's comment: verified, with the rephrase reason.
  const viewer = crypto.createViewerState(hub.rootKey);
  const directory = createApiClient({ baseUrl: hub.url });
  const read = await owners.caseComment({
    caseId,
    postId: post.postIdText,
    commentId: comment.commentIdText,
    writer: writer.session.accountText,
    viewer,
    directory,
  });
  expect(read.ok).toBe(true);
  if (!read.ok) return;
  expect(read.state).toBe("rephrase");
  expect(read.comment).not.toBeNull();
  expect(read.comment?.comment.text).toBe("A fair reply.");
  expect(read.comment?.publishedAt).toBe(0);
  expect(read.reason).toEqual(expect.any(String));

  // The moderator upholds the appeal: the comment is published.
  const decided = await owners.decide(caseId, {
    outcome: "appeal_upheld",
    explanation: "The comment is fair.",
  });
  if (!decided.ok) throw new Error(decided.error.message);
  expect(decided.data).toMatchObject({ outcome: "appeal_upheld", staff: owner });
  const closed = await owners.readCase(caseId);
  if (!closed.ok) throw new Error(closed.error.message);
  expect(closed.data).toMatchObject({ state: "closed" });

  // The comment is now published: the staff read says so, with its publication time.
  const afterRead = await owners.caseComment({
    caseId,
    postId: post.postIdText,
    commentId: comment.commentIdText,
    writer: writer.session.accountText,
    viewer,
    directory,
  });
  expect(afterRead.ok).toBe(true);
  if (!afterRead.ok) return;
  expect(afterRead.state).toBe("published");
  expect(afterRead.comment?.comment.text).toBe("A fair reply.");
  expect(afterRead.comment?.publishedAt).toBeGreaterThan(0);
  viewer.dispose();
});
