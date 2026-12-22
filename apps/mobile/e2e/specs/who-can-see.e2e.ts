// Who can see what an account publishes, and what the app asks of crawlers.

import { expect, test } from "../fixtures";
import {
  expectWelcome,
  findByHandle,
  openAccount,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test("a person shows what they publish only to people who are signed in: somebody without an account finds them no more, a signed-in reader does @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const own = await signedInAccount(page);
  const reader = await secondAccount(newContext);
  const stranger = await (await newContext()).newPage();
  await openApp(stranger);
  await expectWelcome(stranger);
  const finds = () =>
    stranger.evaluate(async (handle) => {
      const search = await fetch(`/profiles/search?q=${handle}`);
      const profile = await fetch(`/profiles/${handle}`);
      return [(await search.text()).includes(handle), profile.status];
    }, own.handle);
  expect(await finds()).toEqual([true, 200]);

  const now = page.getByTestId("readers-now");
  const open = async () => {
    await openProfile(page);
    await openAccount(page);
    await page.getByRole("link", { name: text("readers.link") }).click();
  };
  await open();
  await expect(now).toHaveText(text("readers.nowEverybody"));
  await page.getByRole("button", { name: text("readers.signedIn") }).click();
  await expect(now).toHaveText(text("readers.nowSignedIn"));
  await shoot(page, "who can see");
  await page.getByRole("button", { name: text("readers.limits") }).click();
  await expect(page.getByText(text("readers.limitPhoto"))).toBeVisible();
  await shoot(page, "what this does not do");
  await expectAccessible(page, "who can see");
  await walkScreen(page, "who can see");

  expect(await finds()).toEqual([false, 401]);
  // The page says why it is empty, and a report of it is still possible.
  await openApp(stranger, `/u/${own.handle}`);
  await expect(stranger.getByText(text("visitor.signedInOnly"))).toBeVisible();
  await stranger.getByRole("link", { name: text("visitor.report") }).click();
  await stranger.getByRole("button", { name: text("openReport.addressSend") }).click();
  await expect(stranger.getByTestId("report")).toBeVisible();
  await findByHandle(reader.page, own.handle);
  await expect(
    reader.page.getByTestId("account-header").getByText(`@${own.handle}`, { exact: true }),
  ).toBeVisible();

  // The choice stands in the app loaded again.
  await openApp(page);
  await open();
  await expect(now).toHaveText(text("readers.nowSignedIn"));
});

test("the app asks crawlers not to train on what people publish", async ({ page }) => {
  await openApp(page);
  await expect(page.locator('meta[name="tdm-reservation"]')).toHaveAttribute("content", "1");
  const robots = await page.evaluate(async () => (await fetch("/robots.txt")).text());
  expect(robots).toContain("User-agent: __usage_ai-training\nDisallow: /\n");
});
