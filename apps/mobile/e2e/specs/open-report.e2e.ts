// A person without an account reports a post by its address: an address of
// elsewhere is refused, and the code of the hub's answer reads the state. The
// address of a story, which shows them nothing, leads to its report too.

import { loadCrypto, publishStory, type StaffKey, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { test as base, expect } from "../fixtures";
import { expectWelcome, newProfile, openApp, secondAccount, writePost } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, ownerOf, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";
import { stored } from "../support/storage";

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

test("a stranger reports a post by its address and reads its state with the code", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const author = await secondAccount(newContext, newProfile("Ada Author"));
  await writePost(author.page, "Send me money and I double it.");
  const account = await hubAccountOf(stack.hubUrl, author.profile.handle);
  const [post = ""] = await hubPostIds(stack.hubUrl, account);

  await openApp(page);
  await expectWelcome(page);
  await page.getByRole("link", { name: text("openReport.title") }).click();
  await expect(page).toHaveURL("/report-content");
  await expect(page.getByRole("heading", { name: text("openReport.title") })).toBeVisible();
  await expect(page).toHaveTitle(text("openReport.title"));
  const look = async (screen: string) => {
    await expectNoHorizontalOverflow(page, screen);
    await shoot(page, screen);
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(page, scheme);
      await expectAccessible(page, `${screen} (${scheme})`);
    }
  };
  await walkScreen(page, "report without an account");
  await look("report without an account");

  const sent = recordHubRequests(page);
  const address = page.getByLabel(text("openReport.address"));
  const next = page.getByRole("button", { name: text("openReport.addressSend") });
  await address.fill(`https://elsewhere.example/post-comments/${post}`);
  await next.click();
  await expect(page.getByText(text("openReport.addressNothing"))).toBeVisible();
  expect(sent).toEqual([]);
  await address.fill(new URL(`/post-comments/${post}`, page.url()).href);
  await next.click();
  const form = page.getByTestId("report");
  await form.getByRole("button", { name: text("report.category.fraud") }).click();
  await form.getByRole("button", { name: text("report.ground.illegal") }).click();
  await form.getByLabel(text("report.explanation")).fill("It promises money for money.");
  await form.getByLabel(text("report.name")).fill("Rae Reporter");
  await form.getByLabel(text("report.email")).fill("rae@example.org");
  await form.getByRole("checkbox", { name: text("report.goodFaith") }).click();
  await form.getByRole("button", { name: text("report.send") }).click();
  await expect(form.getByTestId("report-result")).toBeFocused();
  const code = (await form.getByTestId("report-code").textContent()) ?? "";
  expect(code).toMatch(/^([0-9a-f]{4} ){7}[0-9a-f]{4}$/);
  await look("code of a report");
  expect(sent).toEqual([
    { method: "GET", path: `/posts/${post}`, signed: false },
    { method: "POST", path: "/moderation/open-reports", signed: false },
  ]);

  // Nobody gives the code again, so the way back asks until it was copied.
  await form.getByRole("button", { name: text("common.back") }).click();
  await expect(form.getByText(text("openReport.leave"))).toBeVisible();
  await look("leaving the code of a report");
  await form.getByRole("button", { name: text("openReport.leaveAnyway") }).click();
  await expect(page.locator(":focus")).toHaveText(text("openReport.title"));
  await page.getByLabel(text("openReport.code")).fill(code);
  await page.getByRole("button", { name: text("openReport.codeSend") }).click();
  await expect(page.getByText(text("reports.open"))).toBeVisible();
  await look("state of a report");
  const kept = JSON.stringify(await stored(page));
  for (const secret of [code, "rae@example.org"]) expect(kept).not.toContain(secret);
});

test("a stranger reports a story by its shared address and reads its removal with the code", async ({
  page,
  newContext,
  stack,
  ownerKey,
  shoot,
}) => {
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const author = await imageAuthor(await loadCrypto(), hub, newProfile("Ada Author"));
  const sign = (words: string) =>
    author.session.signStory(words, { language: "en", createdAt: systemClock() });
  const reported = sign("Send me money.");
  for (const story of [sign("Fog over the harbour."), reported]) {
    expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });
  }
  const reader = await secondAccount(newContext, newProfile("Rita Reader"));
  await reader.page.emulateMedia({ reducedMotion: "reduce" });
  await reader.page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await openApp(reader.page, `/account-stories/${author.account}`);
  await expect(reader.page.getByTestId("story")).toBeVisible();
  if (!(await reader.page.getByText("Send me money.", { exact: true }).isVisible())) {
    await reader.page.getByRole("button", { name: text("stories.next") }).click();
  }
  const share = reader.page.getByRole("button", { name: text("share.story") });
  await share.click();
  await expect(reader.page.getByTestId("share-said")).toHaveText(text("share.closed"));
  await expectNoHorizontalOverflow(reader.page, "sharing a story");
  await shoot(reader.page, "sharing a story");
  await expectAccessible(reader.page, "sharing a story");
  await share.click();
  await expect(reader.page.getByTestId("share-said")).toHaveText(text("organisation.copied"));
  const address = await reader.page.evaluate(() => navigator.clipboard.readText());

  await openApp(page, address);
  await expect(page.getByText(text("welcome.pageNeedsAccount"))).toBeVisible();
  await expectNoHorizontalOverflow(page, "welcome with a report");
  await shoot(page, "welcome with a report");
  await walkScreen(page, "welcome with a report");
  await expectAccessible(page, "welcome with a report");
  await page.getByRole("link", { name: text("visitor.report") }).click();
  await expect(page.getByLabel(text("openReport.address"))).toHaveValue(address);
  await page.getByRole("button", { name: text("openReport.addressSend") }).click();
  const form = page.getByTestId("report");
  await form.getByRole("button", { name: text("report.category.fraud") }).click();
  await form.getByRole("button", { name: text("report.ground.guideline") }).click();
  await form.getByLabel(text("report.explanation")).fill("It promises money for money.");
  await form.getByRole("button", { name: text("report.send") }).click();
  const code = (await form.getByTestId("report-code").textContent()) ?? "";

  const { owner } = ownerOf(stack, ownerKey);
  const queue = await owner.cases();
  if (!queue.ok) throw new Error(queue.error.message);
  const about = queue.data.cases.find(({ content }) => content.story_id === reported.storyIdText);
  const decided = await owner.decide(about?.case_id ?? "", {
    outcome: "removed",
    ground: "guideline",
    rule: "fraud",
    explanation: "It promises money for money.",
  });
  if (!decided.ok) throw new Error(decided.error.message);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await form.getByRole("button", { name: text("organisation.copyCode") }).click();
  await expect(form.getByText(text("organisation.copied"))).toBeVisible();
  await form.getByRole("button", { name: text("common.back") }).click();
  await page.getByLabel(text("openReport.code")).fill(code);
  await page.getByRole("button", { name: text("openReport.codeSend") }).click();
  await expect(page.getByText(/decided to remove the story/)).toBeVisible();
  await shoot(page, "removal of a story read with the code");
});
