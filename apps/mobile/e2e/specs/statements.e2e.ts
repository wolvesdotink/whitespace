// The author of a post a moderator removed reads the statement of reasons
// with the law, the explanation, the redress and the post's text, and the
// page sends nothing but its two signed reads; another account's page
// holds no statement.

import { loadCrypto, StaffClient, type StaffKey } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { test as base, expect } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** A hub of this file's own, whose first owner, a key made here, decides the case. */
const test = base.extend<object, { ownerKey: StaffKey }>({
  ownerKey: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => use((await loadCrypto()).generateStaffKey()),
    { scope: "worker" },
  ],
  hubEnv: [
    async ({ ownerKey }, use) => use({ WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText }),
    { scope: "worker" },
  ],
});

const BODY = "A post a moderator will remove.";
const LAW = "Section 130 of the Criminal Code";
const EXPLANATION = "The post calls for violence against a group.";

test("the author reads why a moderator removed their post, with the redress and the post @desktop", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  const profile = await signedInAccount(page);
  await writePost(page, BODY);
  const author = await hubAccountOf(stack.hubUrl, profile.handle);
  const [postId] = await hubPostIds(stack.hubUrl, author);
  if (postId === undefined) throw new Error("the hub holds no post of the author");

  // Someone reports the post, and the first owner removes it.
  const crypto = await loadCrypto();
  const rootKey = Buffer.from(stack.hubRootKey, "base64url");
  const reporter = await imageAuthor(crypto, { url: stack.hubUrl, rootKey }, newProfile("Rae"));
  const report = await reporter.client.post("/moderation/reports", {
    body: { post_id: postId, category: "hate", ground: "guideline", explanation: "Hateful." },
  });
  if (!report.ok) throw new Error(report.error.message);
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const signer = ownerKey.staffSigner({ hubRootKey: rootKey, staffId: stack.firstOwner });
  const owner = new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const caseId = queue.data.cases[0]?.case_id ?? "";
  const decision = { outcome: "removed", ground: "illegal", law: LAW, explanation: EXPLANATION };
  const decided = await owner.decide(caseId, { ...decision, delist_media: false } as const);
  if (!decided.ok) throw new Error(decided.error.message);

  // The post is gone from the author's profile.
  await openApp(page, "/profile");
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();

  await openAccount(page);
  const sent = recordHubRequests(page);
  await page.getByRole("button", { name: text("statements.link") }).click();
  const statement = page.getByTestId("statement");
  await expect(statement.getByText(BODY, { exact: true })).toBeVisible();
  for (const sentence of [
    text("statements.illegal", { law: isolated(LAW) }),
    EXPLANATION,
    text("statements.startedByReport"),
    text("statements.complaintNotYet"),
    text("statements.disputeBody"),
    text("statements.courts"),
    text("statements.reference", { caseId }),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  // The moderator's language is not known: no language of the app's.
  await expect(page.getByTestId("statement-explanation")).toHaveAttribute("lang", "");
  expect(sent).toEqual([
    { method: "GET", path: "/moderation/statements", signed: true },
    { method: "GET", path: `/posts/withheld/${postId}`, signed: true },
  ]);
  await expectNoHorizontalOverflow(page, "statements");
  await shoot(page, "statements");
  await walkScreen(page, "statements");
  await expectAccessible(page, "statements");

  const other = await secondAccount(newContext);
  await openProfile(other.page);
  await openAccount(other.page);
  await other.page.getByRole("button", { name: text("statements.link") }).click();
  await expect(other.page.getByTestId("statements-empty")).toHaveText(text("statements.empty"));
});
