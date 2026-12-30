// The own lists: who follows the account and whom it follows. Only the
// owner reaches them, from the profile tab, with the owner's numbers.

import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  follow,
  followLink,
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
  unfollow,
} from "../support/app";
import { tabTo, walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test("the lists of followers and of followed accounts lead to each page, remove a follower after a question, and drop an unfollowed account at once", async ({
  page,
  newContext,
  shoot,
}) => {
  const own = await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  const ben = await secondAccount(newContext, newProfile("Ben Writer"));
  for (const other of [ada, ben]) {
    await openAccountPage(other.page, own.handle);
    await follow(other.page, own);
  }
  await openAccountPage(page, ada.profile.handle);
  await follow(page, ada.profile);

  await openApp(page);
  await openProfile(page);
  // The owner sees the numbers, and only the owner.
  const followers = `2 ${text("ownProfile.followersLink")}`;
  const follows = `1 ${text("ownProfile.followingLink")}`;
  for (const name of [followers, follows]) {
    await expect(page.getByRole("link", { name, exact: true })).toBeVisible();
  }

  // A keyboard opens the list: Tab reaches the link, and Enter follows it
  // inside the app.
  await followLink(
    page,
    page.getByRole("link", { name: followers }),
    async () => {
      await tabTo(page, new RegExp(`^link "${followers}"$`));
      await page.keyboard.press("Enter");
    },
    () => expect(page.getByRole("heading", { name: text("people.followersTitle") })).toBeVisible(),
  );
  const list = page.getByTestId("people-timeline");
  await expect(list.getByText(text("people.private"))).toBeVisible();
  // Newest follow first.
  await expect(list.getByText(/^(Ada Author|Ben Writer)$/)).toHaveText([
    "Ben Writer",
    "Ada Author",
  ]);
  await shoot(page, "followers");
  await walkScreen(page, "followers");

  // Removing a follower asks first; the question takes focus.
  // Ben's row is first, so its button is.
  await list
    .getByRole("button", { name: text("people.remove") })
    .first()
    .click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await expect(page.getByTestId("confirm-question")).toHaveText(
    text("people.removeConfirm", { name: isolated("Ben Writer") }),
  );
  await shoot(page, "remove question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("people.remove") })
    .click();
  await expect(list.getByText("Ben Writer", { exact: true })).toHaveCount(0);
  await expect(list.getByText("Ada Author", { exact: true })).toBeVisible();
  await expect(list.getByTestId("timeline-start")).toBeFocused();
  await expectAnnounced(
    page,
    "announcements",
    text("people.removed", { name: isolated("Ben Writer") }),
  );
  // The hub holds it: Ben's own page of the account offers to follow again.
  await openAccountPage(ben.page, own.handle);
  await expect(
    ben.page.getByRole("button", { name: text("follow.follow"), exact: true }),
  ).toBeEnabled();

  // A row leads to the account's page.
  const row = list.getByRole("link", {
    name: text("feed.openAuthor", {
      name: isolated("Ada Author"),
      handle: isolated(ada.profile.handle),
    }),
  });
  await followLink(
    page,
    row,
    () => row.click(),
    () => expectAccountPage(page, ada.profile.handle),
  );
  await page.goBack();

  await page.getByRole("button", { name: text("common.back") }).click();
  // A click follows the link inside the app too.
  const followingLink = page.getByRole("link", { name: text("ownProfile.followingLink") });
  await followLink(
    page,
    followingLink,
    () => followingLink.click(),
    () => expect(page.getByRole("heading", { name: text("people.followingTitle") })).toBeVisible(),
  );
  const following = page.getByTestId("people-timeline");
  await expect(following.getByText("Ada Author", { exact: true })).toBeVisible();
  await expect(following.getByRole("button", { name: text("people.remove") })).toHaveCount(0);
  await shoot(page, "following");
  await walkScreen(page, "following");

  // An unfollow on a page opened from the list takes the row out at once.
  await following
    .getByRole("link", {
      name: text("feed.openAuthor", {
        name: isolated("Ada Author"),
        handle: isolated(ada.profile.handle),
      }),
    })
    .click();
  await expectAccountPage(page, ada.profile.handle);
  await unfollow(page, ada.profile);
  await page
    .getByTestId("account-actions")
    .getByRole("button", { name: text("common.back") })
    .click();
  await expect(following.getByText("Ada Author", { exact: true })).toHaveCount(0);
  await expect(following.getByText(text("people.emptyTitle"))).toBeVisible();
});
