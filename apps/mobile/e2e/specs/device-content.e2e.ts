// What a blocked device published, against a real hub: somebody signed in on
// another device and posted, the person blocks that device, finds the post in
// its list, and not their own, and deletes it.

import { expect, test } from "../fixtures";
import { confirmWith, newProfile, openApp, secondBrowser, signUp, writePost } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test("the posts of a blocked device are found and deleted", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  test.slow();
  const profile = newProfile();
  const way = await signUp(page, profile);
  await writePost(page, "From the person.");
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  const [kept] = await hubPostIds(stack.hubUrl, account);

  const other = await secondBrowser(newContext, way);
  await writePost(other, "From somebody else.");

  await openApp(page, "/signed-in-devices");
  const published = page.getByRole("link", { name: text("devices.published.title") });
  await expect(page.getByTestId("device")).toHaveCount(2);
  await expect(published).toHaveCount(0);
  await page.getByRole("button", { name: text("devices.block") }).click();
  const block = page.getByTestId("confirm").getByRole("button", { name: text("devices.block") });
  await confirmWith(page, way, () => block.click());
  await published.click();

  const entry = page.getByTestId("published");
  await expect(entry).toHaveCount(1);
  await expect(entry.getByText("From somebody else.")).toBeVisible();
  await expect(page.getByText(text("devices.published.noStories"))).toBeVisible();
  await expectNoHorizontalOverflow(page, "what a device published");
  await shoot(page, "what a device published");
  await walkScreen(page, "what a device published");
  await expectAccessible(page, "what a device published");

  await entry.getByRole("link").click();
  // The text stands on the page before too, and going back too early leaves that one.
  await expect(page).toHaveURL(/\/post-comments\//);
  await expect(page.getByText("From somebody else.").last()).toBeVisible();
  await page.goBack();
  await entry.getByRole("button", { name: text("devices.published.delete") }).click();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("devices.published.delete") })
    .click();
  await expect(page.getByText(text("devices.published.noPosts"))).toBeVisible();
  await expectAnnounced(page, "announcements", text("postMenu.deleted"));
  expect(await hubPostIds(stack.hubUrl, account)).toEqual([kept]);
});
