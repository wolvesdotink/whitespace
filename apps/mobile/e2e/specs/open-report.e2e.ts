// A person without an account reports a post by its address: the page says
// when an address names nothing here, the code comes with the hub's answer,
// and the code reads the state of the report.

import { expect, test } from "../fixtures";
import { expectWelcome, newProfile, openApp, secondAccount, writePost } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";
import { stored } from "../support/storage";

test("a stranger reports a post by its address and reads its state with the code @desktop", async ({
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

  await form.getByRole("button", { name: text("common.back") }).click();
  await expect(page.locator(":focus")).toHaveText(text("openReport.title"));
  await page.getByLabel(text("openReport.code")).fill(code);
  await page.getByRole("button", { name: text("openReport.codeSend") }).click();
  await expect(page.getByText(text("reports.open"))).toBeVisible();
  await look("state of a report");
  const kept = JSON.stringify(await stored(page));
  for (const secret of [code, "rae@example.org"]) expect(kept).not.toContain(secret);
});
