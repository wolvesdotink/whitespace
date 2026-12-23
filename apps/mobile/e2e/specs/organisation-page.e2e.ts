// The way an owner makes an organisation's page public, and what a stranger
// then reads. The hub stores the notice and the website and draws the code.
// It fetches websites only from public addresses, so this suite cannot be
// one: the answers that depend on the check stand in for the hub's.

import type { BrowserContext, Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

const NAME = "Studio North";
const SITE = `https://${"long-name-".repeat(5)}studio.north.example`;
const NOTICE = {
  entity: "Mira North",
  address: "1 Quay Street\n28195 Bremen",
  contact: "+49 421 555",
};
const VERIFIED_AT = 1_800_000_000;

test("an owner sets the notice, names the website and has it checked, and a stranger reads the page @desktop", async ({
  page,
  context,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const button = (label: string) => page.getByRole("button", { name: label, exact: true });

  await signedInAccount(page, newProfile("Vera Viewer"));
  const stranger = await secondAccount(newContext, newProfile("Ada Author"));
  await openApp(page, "/new-organisation");
  await page.getByTestId("organisation-name").fill(NAME);
  await page.getByTestId("organisation-description").fill("Sound and light for small stages.");
  await button(text("newOrganisation.create")).click();
  await expect(page.getByTestId("organisation-missing")).toBeVisible();
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  await inspect(page, "nothing set yet");

  // The notice: the hub refuses an empty one, and the sentence shows at the field.
  await button(text("organisation.setNotice")).click();
  await expect(page.getByTestId("notice-warning")).toBeFocused();
  await expect(page.getByTestId("notice-warning")).toHaveText(text("organisation.noticeWillShow"));
  await page.getByTestId("notice-entity").fill(NOTICE.entity);
  await page.getByTestId("notice-contact").fill(NOTICE.contact);
  await button(text("organisation.saveNotice")).click();
  await expect(page.getByTestId("notice-address")).toBeFocused();
  await expect(page.getByText(text("organisations.error.legalAddress"))).toBeVisible();
  await inspect(page, "legal notice form");
  await page.getByTestId("notice-address").fill(NOTICE.address);
  await button(text("organisation.saveNotice")).click();
  await expect(button(text("organisation.changeNotice"))).toBeFocused();
  await expectAnnounced(page, "announcements", text("organisation.noticeSaved"));

  // The website: the hub refuses a path, and answers the right address with the code.
  await button(text("organisation.nameWebsite")).click();
  await expect(page.getByTestId("website-address")).toBeFocused();
  await page.getByTestId("website-address").fill(`${SITE}/home`);
  await button(text("organisation.nameWebsite")).click();
  await expect(page.getByTestId("website-address")).toBeFocused();
  await expect(page.getByText(text("organisations.error.website"))).toBeVisible();
  await inspect(page, "website form");
  await page.getByTestId("website-address").fill(SITE);
  await button(text("organisation.nameWebsite")).click();
  const proof = page.getByTestId("website-code");
  await expect(proof.locator(":focus")).toHaveText(text("organisation.putCode"));
  await expect(proof.getByText(`${SITE}/.well-known/whitespace-verification.txt`)).toBeVisible();
  await expect(
    proof.getByText(SITE.replace("https://", "_whitespace-verification."), { exact: true }),
  ).toBeVisible();
  const code = await proof.getByText(/^[0-9a-f]{32}$/).textContent();

  // The button says that it copied only once the clipboard holds the code.
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await button(text("organisation.copyCode")).click();
  await expect(proof.getByText(text("organisation.copied"))).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(code);
  await page.evaluate(() => {
    navigator.clipboard.writeText = () => Promise.reject(new Error("refused"));
  });
  await button(text("organisation.copyFile")).click();
  await expect(proof.getByText(text("organisation.copyFailed"))).toBeVisible();

  // The page read again keeps the notice and the website, and asks the hub for the same code.
  await openApp(page, `/organisation/${id}`);
  await button(text("organisation.showCode")).click();
  await expect(proof.getByText(code ?? "no code", { exact: true })).toBeVisible();

  // Before the check, the stranger reads the hub's own "not there".
  const missing = text("organisationPage.missing");
  await openApp(stranger.page, `/organisation-page/${id}`);
  await expect(stranger.page.getByTestId("organisation-page-missing")).toHaveText(missing);
  await inspect(stranger.page, "no public page");

  // A check that finds no file, held until the button shows that it runs.
  let answer = () => {};
  const held = new Promise<void>((resolve) => {
    answer = resolve;
  });
  await page.route(`**/organisations/${id}/website/check`, async (route) => {
    await held;
    await route.fulfill({
      status: 422,
      contentType: "application/problem+json",
      json: { title: "Refused", status: 422, code: "website_file_missing" },
    });
  });
  await button(text("organisation.check")).click();
  await expect(button(text("organisation.checking"))).toBeDisabled();
  answer();
  const failed = page.getByTestId("change-failed");
  await expect(failed).toHaveText(text("organisations.error.fileMissing"));
  await expect(failed).toBeFocused();
  await inspect(page, "check failed");

  // From here the organisation is verified for both, with what the hub stores of it.
  const read = page.waitForResponse((response) => response.url().endsWith(`/organisations/${id}`));
  await openApp(page, `/organisation/${id}`);
  const stored: Record<string, unknown> = await (await read).json();
  const { role, created_at, ...open } = stored;
  const publicPage = { ...open, verified: true, verified_at: VERIFIED_AT };
  const verify = (on: BrowserContext, json: object) =>
    on.route(new RegExp(`/organisations/${id}(/website/check)?$`), (route) =>
      route.fulfill({ json }),
    );
  await verify(context, { ...publicPage, role, created_at });
  await verify(stranger.page.context(), publicPage);
  await page.unroute(`**/organisations/${id}/website/check`);
  await button(text("organisation.check")).click();
  await expect(page.getByText(text("organisation.isPublic"))).toBeVisible();
  await expect(page.locator(":focus")).toHaveText(text("organisation.publicPage"));
  await expectAnnounced(page, "announcements", text("organisation.nowPublic"));
  await inspect(page, "organisation verified");
  await button(text("organisation.changeWebsite")).click();
  await expect(page.getByTestId("website-warning")).toBeFocused();

  await openApp(stranger.page, `/organisation-page/${id}`);
  await expect(stranger.page.getByRole("heading", { name: NAME, exact: true })).toBeVisible();
  await expect(stranger.page.getByTestId("organisation-notice")).toContainText("28195 Bremen");
  await expect(stranger.page.getByText("Vera Viewer")).toHaveCount(0);
  await inspect(stranger.page, "public page");
  await stranger.page.getByRole("button", { name: text("share.page"), exact: true }).click();
  await expect(stranger.page.getByTestId("share-said")).toHaveText(text("share.closed"));

  // The press opens the website beside the app, which stays.
  await stranger.page.context().route(`${SITE}/**`, (route) => route.fulfill({ body: "North" }));
  const opened = stranger.page.context().waitForEvent("page");
  const link = text("organisationPage.openWebsite", { website: isolated(SITE) });
  await stranger.page.getByRole("link", { name: link, exact: true }).click();
  expect((await opened).url()).toBe(`${SITE}/`);
  await expect(stranger.page.getByTestId("website-mark")).toBeVisible();
});
