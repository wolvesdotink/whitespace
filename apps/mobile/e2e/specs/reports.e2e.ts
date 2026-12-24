// A person who reported a post reads on their reports page that it is not
// decided yet, then follows the notification of the decision to the page
// and reads the decision of no action with the redress, lodges a complaint
// from the page, which staff read as the reporter's, and reads the removal
// that replaced the decision once a moderator reversed it; the page sends
// nothing but its signed read and the complaint. A person reports the page
// of an organisation from the page itself, and its owner reads the removal.

import { loadCrypto, StaffClient, type StaffKey } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { test as base, expect } from "../fixtures";
import type { Stack } from "../harness/stack";
import {
  isolated,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { createOrganisation, decideComplaint, ownAuthor, recordHubRequests } from "../support/hub";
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
    async ({ ownerKey }, use) =>
      use({
        WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText,
        WS_TEST_HUB_PROVES_WEBSITES: "yes",
      }),
    { scope: "worker" },
  ],
  // The notifications module writes a decided report's notification in its handler.
  hubHandlers: [true, { scope: "worker" }],
});

const REASONS = "The post still threatens a neighbour by name.";

/** A sentence with a day the hub gave in seconds, in the browser's zone. */
function onDay(id: MessageId, seconds: number, content = "post"): string {
  const intl = createIntl({ locale: "en-GB", messages: MESSAGES.en, timeZone: "UTC" });
  return intl.formatMessage({ id }, { date: new Date(seconds * 1000), content });
}

/** The hub's first owner, who moderates, and how they sign. */
function ownerOf(stack: Stack, ownerKey: StaffKey) {
  if (stack.firstOwner === undefined) throw new Error("the hub enrolled no first owner");
  const hubRootKey = Buffer.from(stack.hubRootKey, "base64url");
  const signer = ownerKey.staffSigner({ hubRootKey, staffId: stack.firstOwner });
  const owner = new StaffClient({ baseUrl: stack.hubUrl, signer, allowCleartextSigning: true });
  return { owner, signer };
}

test("a reporter reads what became of their report, with the redress, complains from the page, and reads the removal in its place @desktop", async ({
  page,
  stack,
  ownerKey,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const rootKey = Buffer.from(stack.hubRootKey, "base64url");
  const author = await imageAuthor(crypto, { url: stack.hubUrl, rootKey }, newProfile("Ada"));
  const posted = await author.publish("A post someone will report.", []);
  if (posted.kind !== "published") throw new Error("the hub did not publish the post");

  // The person reports it through the hub's API, signed with the app's account.
  await signedInAccount(page);
  const reporter = await ownAuthor(page, crypto, stack);
  const sent = await reporter.client.post("/moderation/reports", {
    body: {
      post_id: posted.postId,
      category: "harassment",
      ground: "guideline",
      explanation: "A threat.",
    },
  });
  if (!sent.ok) throw new Error(sent.error.message);
  const reportId = sent.data.report_id;

  await openProfile(page);
  // The profile has read its posts, so no request of its own follows.
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();
  await openAccount(page);
  const opened = recordHubRequests(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  const entry = page.getByTestId("report");
  await expect(entry.getByText(text("reports.open"), { exact: true })).toBeVisible();
  await expect(
    entry.getByText(text("reports.reference", { reportId }), { exact: true }),
  ).toBeVisible();
  await expect(entry.getByText(text("statements.courts"))).toHaveCount(0);
  expect(opened).toEqual([{ method: "GET", path: "/moderation/reports", signed: true }]);
  await expectNoHorizontalOverflow(page, "reports");
  await shoot(page, "reports");

  // The first owner decides no action.
  const { owner, signer } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const caseId = queue.data.cases[0]?.case_id ?? "";
  const decided = await owner.decide(caseId, {
    outcome: "no_action",
    explanation: "Not a threat.",
  });
  if (!decided.ok) throw new Error(decided.error.message);
  const read = await reporter.client.get("/moderation/reports", { query: {} });
  if (!read.ok) throw new Error(read.error.message);
  const decidedAt = read.data.reports[0]?.decision?.decided_at ?? 0;
  // The handler writes the notification after the decision commits.
  const notified = async () => {
    const answer = await reporter.client.get("/notifications/mine");
    return answer.ok ? answer.data.notifications.length : answer.error.message;
  };
  await expect.poll(notified).toBe(1);

  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  const notice = page.getByTestId("notification");
  await expect(
    notice.getByText(text("notifications.reportDecided"), { exact: true }),
  ).toBeVisible();
  const requests = recordHubRequests(page);
  await notice.getByRole("link", { name: text("reports.link") }).click();
  for (const sentence of [
    onDay("reports.noAction", decidedAt),
    text("reports.byPerson"),
    text("statements.complaintPossible"),
    text("statements.disputeBody"),
    text("statements.courts"),
  ]) {
    await expect(entry.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expect(entry.getByText("Not a threat.")).toHaveCount(0);
  await expectNoHorizontalOverflow(page, "decided report");
  await shoot(page, "decided report");
  await walkScreen(page, "reports");
  await expectAccessible(page, "reports");

  // The complaint, with the hub's answer held: the button says so and is off.
  await entry.getByRole("button", { name: new RegExp(`^${text("complaint.open")} `) }).click();
  await entry.getByLabel(text("complaint.label")).fill(REASONS);
  let arrived = () => {};
  const held = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const isComplaint = (url: URL) => url.pathname === "/moderation/complaints";
  await page.route(
    isComplaint,
    async (route) => {
      arrived();
      await released;
      await route.fallback();
    },
    { times: 1 },
  );
  const answer = page.waitForResponse((response) => isComplaint(new URL(response.url())));
  await entry.getByRole("button", { name: text("complaint.send") }).click();
  await held;
  await expect(entry.getByRole("button", { name: text("complaint.sending") })).toBeDisabled();
  release();
  const confirmation = await (await answer).json();
  const received: unknown = confirmation.received_at;
  const complaintId: unknown = confirmation.complaint_id;
  if (typeof received !== "number") throw new Error("the hub answered no time");
  if (typeof complaintId !== "string") throw new Error("the hub answered no complaint id");
  const lodged = entry.getByTestId("statement-complaint");
  await expect(lodged).toHaveText(onDay("statements.complaintLodged", received));
  await expect(lodged).toBeFocused();
  expect(requests).toEqual([
    { method: "GET", path: "/moderation/reports", signed: true },
    { method: "POST", path: "/moderation/complaints", signed: true },
  ]);

  const staffRead = await owner.readCase(caseId);
  if (!staffRead.ok) throw new Error(staffRead.error.message);
  expect(
    staffRead.data.complaints.map(({ party, explanation }) => ({ party, explanation })),
  ).toEqual([{ party: "reporter", explanation: REASONS }]);

  // A moderator reverses the complaint with a removal: the page reads it in place of the decision.
  const reversal = await decideComplaint(stack.hubUrl, signer, complaintId, {
    outcome: "reversed",
    reasons: REASONS,
    removal: { ground: "guideline", rule: "harassment", explanation: "A threat by name." },
  });
  await openApp(page, "/profile");
  // The profile has read its posts, so no request of its own follows.
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();
  await openAccount(page);
  const reread = recordHubRequests(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  for (const sentence of [
    onDay("reports.reversed", reversal.decided_at),
    onDay("reports.replaced", reversal.decided_at),
    text("reports.replacedGuideline", { content: "post" }),
    onDay("reports.noAction", decidedAt),
    onDay("statements.complaintReversed", reversal.decided_at),
  ]) {
    await expect(entry.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expect(entry.getByTestId("complaint-reasons")).toHaveText(REASONS);
  await expect(entry.getByText(text("statements.incomplete"))).toHaveCount(0);
  expect(reread).toEqual([{ method: "GET", path: "/moderation/reports", signed: true }]);
  await expectAccessible(page, "replaced decision");
});

test("a person reports an organisation's page from the page, and its owner reads the removal", async ({
  page,
  stack,
  ownerKey,
  shoot,
}) => {
  // One account owns the organisation and reports it, so the page reads both sides.
  await signedInAccount(page);
  const { client } = await ownAuthor(page, await loadCrypto(), stack);
  const words = {
    name: "Studio North",
    description: "Sound and light for small stages.",
    website: `https://${"long-name-".repeat(5)}studio.north.example`,
    legal_notice: { entity: "Mira North", address: "1 Quay Street", contact: "+49 421 555" },
  };
  const id = await createOrganisation(client, words);

  await openApp(page, `/organisation-page/${id}`);
  const name = text("report.openOrganisationName", { name: isolated(words.name) });
  await page.getByRole("link", { name }).click();
  const form = page.getByTestId("report");
  await expect(page.locator(":focus")).toHaveText(text("report.organisationTitle"));
  await form.getByRole("button", { name: text("report.category.harassment") }).click();
  await form.getByRole("button", { name: text("report.ground.guideline") }).click();
  await form.getByLabel(text("report.explanation")).fill(REASONS);
  await expectNoHorizontalOverflow(page, "organisation report form");
  await shoot(page, "organisation report form");
  await expectAccessible(page, "organisation report form");
  await form.getByRole("button", { name: text("report.send") }).click();
  await expect(form.getByTestId("report-result")).toBeFocused();

  // The first owner removes the page, which is then there for nobody but its members.
  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const about = queue.data.cases.find(({ content }) => content.organisation_id === id);
  const decided = await owner.decide(about?.case_id ?? "", {
    outcome: "removed",
    ground: "guideline",
    rule: "harassment",
    explanation: "It mocks a neighbour.",
  });
  if (!decided.ok) throw new Error(decided.error.message);
  await openApp(page, `/organisation-page/${id}`);
  await expect(page.getByTestId("organisation-page-missing")).toBeVisible();

  // The handler writes the notifications after the decision commits.
  const notified = async () => {
    const answer = await client.get("/notifications/mine");
    return answer.ok ? answer.data.notifications.length : answer.error.message;
  };
  await expect.poll(notified).toBe(2);
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  await page
    .getByTestId("notification")
    .filter({ hasText: text("notifications.organisationRemoved") })
    .getByRole("link", { name: text("statements.link") })
    .click();
  const statement = page.getByTestId("statement");
  for (const sentence of [
    words.name,
    words.description,
    words.website,
    text("statements.rule.harassment", { content: "organisation" }),
    text("statements.organisationNotice"),
    text("statements.organisationWayBack"),
  ]) {
    await expect(statement.getByText(sentence, { exact: true })).toBeVisible();
  }
  await expectNoHorizontalOverflow(page, "removed organisation");
  await shoot(page, "removed organisation");
  await expectAccessible(page, "removed organisation");

  // The reporter's list names the organisation and says what became of the report.
  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("button", { name: text("reports.link") }).click();
  for (const sentence of [onDay("reports.removed", decided.data.decided_at, "organisation")]) {
    await expect(page.getByTestId("report").getByText(sentence, { exact: true })).toBeVisible();
  }
});
