// axe on every screen of the feed, the composer, the pages and the lists,
// in light and dark, with posts on them.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  follow,
  newProfile,
  openAccountPage,
  openApp,
  openComposer,
  openFeed,
  openProfile,
  openTab,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible } from "../support/checks";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

// Two accounts and axe twice on each screen take up to 50 seconds on a busy machine of CI.
test.setTimeout(120_000);

async function check(page: Page, screen: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${screen} (${scheme})`);
  }
  await showScheme(page, null);
}

test("every screen of the feed, the composer, the pages and the lists passes axe in light and dark @desktop", async ({
  page,
  newContext,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  await writePost(ada.page, "A post for the feed.");
  const own = await signedInAccount(page);
  await openAccountPage(ada.page, own.handle);
  await follow(ada.page, own);
  await openAccountPage(page, ada.profile.handle);
  await check(page, "account page");
  await follow(page, ada.profile);
  await check(page, "account page followed");

  await openApp(page);
  await openFeed(page);
  await expect(page.getByTestId("home-feed").getByText("A post for the feed.")).toBeVisible();
  await check(page, "feed");
  await openTab(page, "tabs.explore");
  await page.getByTestId("search-field").fill("a");
  await page.getByRole("button", { name: text("search.go"), exact: true }).click();
  await expect(page.getByTestId("search-field")).toHaveAttribute("aria-invalid", "true");
  await check(page, "explore with a short query");
  await page.getByRole("link", { name: text("topic.music"), exact: true }).click();
  await expect(page.getByText(text("topic.empty"))).toBeVisible();
  await check(page, "topic");
  await page.goBack();
  await page.getByRole("link", { name: text("area.title"), exact: true }).click();
  await check(page, "places");
  await page.getByTestId("area-search").fill("zuri");
  await page.getByRole("link", { name: "Zurich, Switzerland", exact: true }).click();
  await expect(page.getByText(text("area.empty"))).toBeVisible();
  await check(page, "place");
  await page.goBack();
  await page.goBack();
  await openComposer(page);
  await check(page, "composer");
  await page.getByTestId("compose-text").fill("x".repeat(5001));
  await check(page, "composer over the limit");
  await page.getByRole("button", { name: text("compose.changeLanguage") }).click();
  await check(page, "composer languages");
  await page.getByRole("button", { name: text("topic.change") }).click();
  await check(page, "composer topics");
  await page.getByRole("button", { name: text("area.change") }).click();
  await page.getByTestId("area-search").fill("zuri");
  await check(page, "composer places");
  await page.getByTestId("compose-text").fill("An own post.");
  await page
    .getByTestId("compose")
    .getByRole("button", { name: text("compose.post"), exact: true })
    .click();
  await expect(page.getByTestId("own-timeline").getByText("An own post.")).toBeVisible();
  await check(page, "profile with a post");
  await page
    .getByTestId("own-timeline")
    .getByRole("button", { name: text("postMenu.label") })
    .click();
  await page.getByRole("button", { name: text("postMenu.delete") }).click();
  await check(page, "delete question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("common.cancel") })
    .click();

  await openProfile(page);
  await page.getByRole("link", { name: text("ownProfile.followersLink") }).click();
  await expect(page.getByTestId("people-timeline").getByText("Ada Author")).toBeVisible();
  await check(page, "followers");
  await page.getByRole("button", { name: text("people.remove") }).click();
  await check(page, "remove question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("common.cancel") })
    .click();
  await page.getByRole("button", { name: text("common.back") }).click();
  await page.getByRole("link", { name: text("ownProfile.followingLink") }).click();
  await expect(page.getByTestId("people-timeline").getByText("Ada Author")).toBeVisible();
  await check(page, "following");

  await openApp(page, "/u/e2e_nobody_has_this");
  await expect(page.getByRole("heading", { name: text("accountPage.missingTitle") })).toBeVisible();
  await check(page, "unknown handle");
  await openApp(page, "/no/such/page");
  await check(page, "not found");
});
