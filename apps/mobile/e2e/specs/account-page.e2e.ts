// Another account's page: by its address and through the Explore tab,
// following and unfollowing, an unknown handle, and the own handle.

import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  feedPost,
  follow,
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openFeed,
  openTab,
  secondAccount,
  signedInAccount,
  unfollow,
  writePost,
} from "../support/app";
import { expectNoDigits } from "../support/checks";
import { hubAccountOf, hubPostIds, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test("following an account found on the Explore tab brings its posts into the feed, and unfollowing takes them out @desktop", async ({
  page,
  stack,
  newContext,
  shoot,
}) => {
  const author = await secondAccount(newContext, newProfile("Ada Author"));
  await signedInAccount(page);
  await openFeed(page);
  await expect(page.getByRole("button", { name: text("feed.emptyAction") })).toBeVisible();

  await openTab(page, "tabs.explore");
  await expect(
    page.getByRole("heading", { name: text("explore.heading"), exact: true }),
  ).toBeVisible();
  // The sample holds posts, or is empty if a draw of this minute came before
  // the first of them: either shows that its first read has answered.
  await expect(
    page.getByText(text("explore.empty")).or(page.getByRole("article")).first(),
  ).toBeVisible();
  await walkScreen(page, "explore");
  // Published once Explore was read, so nothing of the author is known yet.
  await writePost(author.page, "A post from before the follow.");
  const account = await hubAccountOf(stack.hubUrl, author.profile.handle);
  const postIds = await hubPostIds(stack.hubUrl, account);
  // Typing sends nothing; searching then opening the result sends the reads it shows.
  const sent = recordHubRequests(page);
  await page.getByTestId("search-field").fill(`@${author.profile.handle}`);
  await shoot(page, "explore with a handle");
  expect(sent, "typing sent a request").toEqual([]);
  await page.getByRole("button", { name: text("search.go"), exact: true }).click();
  await page.getByTestId("search-results").waitFor();
  expect(
    sent.find((r) => r.path.startsWith("/profiles/search")),
    "the search request is unsigned",
  ).toMatchObject({ signed: false });
  sent.length = 0;
  await page
    .getByTestId("search-results")
    .getByText(`@${author.profile.handle}`, { exact: true })
    .click();
  await expectAccountPage(page, author.profile.handle);
  const pagePosts = page.getByTestId("account-timeline");
  await expect(
    pagePosts.getByText("A post from before the follow.", { exact: true }),
  ).toBeVisible();
  // Each read once: a request sent twice fails here too.
  expect(
    sent
      .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`)
      .sort(),
  ).toEqual(
    [
      `GET /profiles/${author.profile.handle} unsigned`,
      `GET /posts/by-account/${account} unsigned`,
      `GET /posts/highlights/${account} unsigned`,
      `GET /directory/accounts/${account}/root-key unsigned`,
      // Whether the header offers the account's stories.
      `GET /stories/by-account/${account} unsigned`,
      // The organisations the account shows.
      `GET /organisations/of/${account} signed`,
      // Whether this account follows or blocks that one is the viewer's own state.
      `GET /social/following/${account} signed`,
      `GET /social/blocks/${account} signed`,
      // What the account raises money for, as everybody reads it.
      `GET /payments/goals/${account} unsigned`,
      // And who supports it and lets everybody know.
      `GET /payments/supporters/${account} unsigned`,
      // So is whether it can support that one.
      `GET /payments/recipients/${account} signed`,
      // So is whether it likes each post the page shows.
      `GET /social/post-likes?post_ids=${postIds.join(",")} signed`,
    ].sort(),
  );

  // No number of followers or follows shows to anyone but its owner: once
  // the handle (its hex digits), the name, the post and its date are out, no
  // digit is left in the page's text or in any accessible name on it. The
  // date line holds a date and nothing else, so no number hides beside it.
  const dates = await page.getByTestId("account-page").getByTestId("post-date").allTextContents();
  expect(dates).toHaveLength(1);
  for (const date of dates) expect(date).toMatch(/^\d{1,2} \p{L}{3,4} \d{4}$/u);
  const shown = [
    author.profile.handle,
    author.profile.name,
    "A post from before the follow.",
    ...dates,
  ];
  await expect(page.getByTestId("profile-own-numbers")).toHaveCount(0);
  await expect(page.getByText(text("ownProfile.numbersPrivate"))).toHaveCount(0);
  await expectNoDigits(page.getByTestId("account-page"), "the account page", shown);
  await shoot(page, "account page");
  await walkScreen(page, "account page");

  // A follow that fails says so on a line of its own above the buttons.
  await page.route(/\/social\/following\//, (route) => route.abort(), { times: 1 });
  const actions = page.getByTestId("account-actions");
  await actions.getByRole("button", { name: text("follow.follow"), exact: true }).click();
  const [notice, back] = [actions.getByRole("alert"), actions.getByRole("button").first()];
  const [said, buttons] = [await notice.boundingBox(), await back.boundingBox()];
  expect((said?.y ?? 0) + (said?.height ?? 0)).toBeLessThanOrEqual(buttons?.y ?? 0);
  await follow(page, author.profile);
  await expectAnnounced(
    page,
    "announcements",
    text("follow.youFollow", { name: isolated(author.profile.name) }),
  );
  await shoot(page, "account page followed");
  // The owner's numbers still do not show here after the follow.
  await expectNoDigits(page.getByTestId("account-page"), "the followed account page", shown);

  // The feed reads again when the home tab comes back after a follow.
  await page
    .getByTestId("account-actions")
    .getByRole("button", { name: text("common.back") })
    .click();
  await openFeed(page);
  await expect(feedPost(page, "A post from before the follow.")).toBeVisible();
  // Nor does a byline of the feed show a number.
  await expectNoDigits(page.getByTestId("home-feed").getByTestId("byline"), "a feed byline", [
    author.profile.handle,
    author.profile.name,
  ]);
  // A new post shows after a refresh, not by itself.
  await writePost(author.page, "A post from after the follow.");
  await expect(feedPost(page, "A post from after the follow.")).toHaveCount(0);
  await page.getByRole("button", { name: text("feed.refresh") }).click();
  await expect(feedPost(page, "A post from after the follow.")).toBeVisible();
  await expect(
    page.getByTestId("home-feed").getByText(/A post from (before|after) the follow\./),
  ).toHaveText(["A post from after the follow.", "A post from before the follow."]);

  // Unfollowing from the author's byline takes the posts out at once.
  await page
    .getByTestId("home-feed")
    .getByRole("link", {
      name: text("feed.openAuthor", {
        name: isolated(author.profile.name),
        handle: isolated(author.profile.handle),
      }),
    })
    .first()
    .click();
  await expectAccountPage(page, author.profile.handle);
  await unfollow(page, author.profile);
  await expectAnnounced(
    page,
    "announcements",
    text("follow.youUnfollowed", { name: isolated(author.profile.name) }),
  );
  await page
    .getByTestId("account-actions")
    .getByRole("button", { name: text("common.back") })
    .click();
  await expect(page.getByRole("button", { name: text("feed.emptyAction") })).toBeVisible();
  await expect(feedPost(page, "A post from before the follow.")).toHaveCount(0);

  // The hub holds the unfollow: a new page load reads it again.
  await openAccountPage(page, author.profile.handle);
  await expect(
    page.getByRole("button", { name: text("follow.follow"), exact: true }),
  ).toBeEnabled();

  // Block the author: the confirmation opens, the follow control hides,
  // the blocked accounts list holds the account, and unblock brings it back.
  await page.getByRole("button", { name: text("block.block"), exact: true }).click();
  const confirm = page.getByTestId("confirm");
  await expect(confirm).toBeVisible();
  await expect(confirm.getByText(new RegExp(`@.*${author.profile.handle}`))).toBeVisible();
  await shoot(page, "block question");
  // On a small phone with text twice as large, the question scrolls and
  // both answers stay in reach.
  const { width, height } = page.viewportSize() ?? { width: 360, height: 780 };
  await page.setViewportSize({ width: 320, height: 568 });
  await page.getByTestId("account-actions").evaluate((bar) => {
    const sizes = [...bar.querySelectorAll<HTMLElement>("*")].map((element) => {
      const { fontSize, lineHeight } = getComputedStyle(element);
      return { element, fontSize, lineHeight };
    });
    for (const { element, fontSize, lineHeight } of sizes) {
      element.style.fontSize = `${Number.parseFloat(fontSize) * 2}px`;
      element.style.lineHeight = `${Number.parseFloat(lineHeight) * 2}px`;
    }
  });
  for (const answer of ["common.cancel", "block.block"] as const) {
    await expect(confirm.getByRole("button", { name: text(answer) })).toBeInViewport({ ratio: 1 });
  }
  await page.setViewportSize({ width, height });
  await confirm.getByRole("button", { name: text("block.block") }).click();
  await expect(
    page.getByRole("button", { name: text("block.unblock"), exact: true }),
  ).toBeEnabled();
  // The follow control is gone while the block stands.
  await expect(page.getByTestId("follow-control")).toHaveCount(0);
  await shoot(page, "account page blocked");

  // The blocked accounts list shows the account.
  await page
    .getByTestId("account-actions")
    .getByRole("button", { name: text("common.back") })
    .click();
  await openTab(page, "tabs.profile");
  await page.getByRole("link", { name: text("block.listLink") }).click();
  const blockedList = page.getByTestId("blocked-list");
  await expect(page.getByRole("heading", { name: text("block.listTitle") })).toBeVisible();
  await expect(blockedList.getByText(author.profile.name)).toBeVisible();
  await walkScreen(page, "blocked list");
  await expectNoDigits(blockedList, "the blocked list", [
    author.profile.handle,
    author.profile.name,
  ]);

  // Unblock from the list: the row leaves.
  await blockedList.getByRole("button", { name: text("block.unblock") }).click();
  await expect(blockedList.getByText(author.profile.name)).toHaveCount(0);
  await expect(page.getByText(text("block.emptyTitle"))).toBeVisible();
  await shoot(page, "blocked list empty");

  // Back on the author's page: the follow control is back. The step back
  // ends before the address changes, or it would undo the new page load.
  await page.getByRole("button", { name: text("common.back") }).click();
  await expect(page.getByRole("link", { name: text("block.listLink") })).toBeVisible();
  await openAccountPage(page, author.profile.handle);
  await expect(
    page.getByRole("button", { name: text("follow.follow"), exact: true }),
  ).toBeEnabled();
  await expect(page.getByRole("button", { name: text("block.block"), exact: true })).toBeEnabled();
});

test("a page opened by its address shows the account, an unknown handle says so, and the own handle opens the profile tab", async ({
  page,
  newContext,
  shoot,
}) => {
  const other = await secondAccount(newContext);
  const own = await signedInAccount(page);
  // The blocked accounts are read as the app opens, and end before the first
  // unsigned list that needs them starts.
  const sent = recordHubRequests(page);
  await openApp(page, "/explore");
  await expect(
    page.getByText(text("explore.empty")).or(page.getByRole("article")).first(),
  ).toBeVisible();
  const paths = sent.map(({ path }) => path.replace(/\?.*/, ""));
  expect(paths.filter((path) => path === "/social/blocks" || path === "/posts/explore")).toEqual([
    "/social/blocks",
    "/posts/explore",
  ]);
  sent.length = 0;
  await openAccountPage(page, other.profile.handle);
  await expect.poll(() => sent.map(({ path }) => path)).toContain("/social/blocks?limit=100");
  await expect(
    page.getByTestId("account-header").getByText(other.profile.name, { exact: true }),
  ).toBeVisible();
  await expect(page.getByText(text("timeline.emptyTitle"))).toBeVisible();

  await openApp(page, "/u/e2e_nobody_has_this");
  await expect(page.getByRole("heading", { name: text("accountPage.missingTitle") })).toBeVisible();
  await expect(
    page.getByText(text("accountPage.missingBody", { handle: isolated("e2e_nobody_has_this") })),
  ).toBeVisible();
  await shoot(page, "unknown handle");
  await walkScreen(page, "unknown handle");

  await openApp(page, `/u/${own.handle}`);
  await expect(page).toHaveURL(/\/profile$/);
  await expect(page.getByTestId("profile-header").getByText(`@${own.handle}`)).toBeVisible();

  // Through the Explore tab, a query that is too short says so at the field.
  await openTab(page, "tabs.explore");
  await page.getByTestId("search-field").fill("a");
  await page.getByRole("button", { name: text("search.go"), exact: true }).click();
  await expect(page.getByTestId("search-field")).toHaveAttribute("aria-invalid", "true");
  await shoot(page, "explore with a short query");
  // Enter in the field runs the same check, and searches nothing.
  await page.getByTestId("search-field").fill("b");
  await expect(page.getByTestId("search-field")).not.toHaveAttribute("aria-invalid", "true");
  await page.getByTestId("search-field").press("Enter");
  await expect(page.getByTestId("search-field")).toHaveAttribute("aria-invalid", "true");
  await expect(page).toHaveURL(/\/explore$/);
});
