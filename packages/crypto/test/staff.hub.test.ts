// Staff requests against the real hub: the first owner of the hub's setting
// enrols a moderator, who is staff but not an owner, and the log shows it;
// the moderator reads the queue, the case a report opened and its post, and decides it.

import { ApiProblem, createApiClient } from "@whitespace/api-client";
import {
  createAccount,
  loadCrypto,
  MemorySecretStore,
  readPost,
  StaffClient,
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
    body: post.body,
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
    },
  ]);
  const log = await owners.log();
  if (!log.ok) throw new Error(log.error.message);
  expect(log.data.entries[0]).toMatchObject({
    action: "case_read",
    actor: owner,
    resource: caseId,
  });

  // The post, through the public route, as anyone reads it.
  const reader = createApiClient({ baseUrl: hub.url });
  const viewer = crypto.createViewerState(hub.rootKey);
  const target = { client: reader, viewer, postId: post.postIdText, author: content.author };
  const shown = await readPost(target);
  if (shown.kind !== "verified") throw new Error(`the post read as ${shown.kind}`);
  expect(shown.post.blocks.map((block) => block.text)).toEqual(["A post to report."]);
  const deleted = await author.client.delete("/posts/{post_id}", {
    path: { post_id: post.postIdText },
  });
  if (!deleted.ok) throw new Error(deleted.error.message);
  expect(await readPost(target)).toEqual({ kind: "not_found" });
  viewer.dispose();

  // The moderator decides the case, and the case shows the decision.
  const decision = { outcome: "no_action", explanation: "Nothing here breaks a rule." } as const;
  const decided = await owners.decide(caseId, decision);
  if (!decided.ok) throw new Error(decided.error.message);
  expect(decided.data).toMatchObject({ ...decision, staff: owner, withheld: false });
  const closed = await owners.readCase(caseId);
  if (!closed.ok) throw new Error(closed.error.message);
  expect(closed.data).toMatchObject({ state: "closed", decision: decided.data });
});
