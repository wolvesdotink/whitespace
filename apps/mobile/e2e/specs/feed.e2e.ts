// The following feed with the posts of two accounts: their order, the next
// page, a refresh, and a post its author deleted.

import { expect, test } from "../fixtures";
import {
  deleteNewestPost,
  expectAccountPage,
  feedPost,
  follow,
  followLink,
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openFeed,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** How many posts the hub serves on one page of the feed, by default. */
const PAGE = 20;

test("the feed shows two accounts' posts newest first, the next page on request, and a refresh", async ({
  page,
  newContext,
  shoot,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  const ben = await secondAccount(newContext, newProfile("Ben Writer"));
  await signedInAccount(page);
  for (const author of [ada, ben]) {
    await openAccountPage(page, author.profile.handle);
    await follow(page, author.profile);
  }

  await writePost(ada.page, "The oldest post, from Ada.");
  // More than a page between the oldest post and the newest two.
  const fillers = PAGE - 1;
  // In pairs, so that neither has a run, behind whose newest post the others would stand.
  for (let i = 1; i <= Math.ceil(fillers / 2); i++) {
    const pair = [writePost(ada.page, `Ada, post ${i}.`)];
    if (2 * i <= fillers) pair.push(writePost(ben.page, `Ben, post ${i}.`));
    await Promise.all(pair);
  }
  await writePost(ben.page, "Ben, second newest.");
  await writePost(ada.page, "Ada, newest.");

  const sent = recordHubRequests(page);
  await openApp(page);
  await openFeed(page);
  const feed = page.getByTestId("home-feed");
  await expect(feedPost(page, "Ada, newest.")).toBeVisible();
  await expect(feed.getByText(/^(Ada|Ben), (newest|second newest)\.$/)).toHaveText([
    "Ada, newest.",
    "Ben, second newest.",
  ]);
  // Each post names its author, which leads to the author's page.
  await expect(
    feed
      .getByRole("link", {
        name: text("feed.openAuthor", {
          name: isolated(ada.profile.name),
          handle: isolated(ada.profile.handle),
        }),
      })
      .first(),
  ).toBeVisible();
  const feedReads = () => sent.filter(({ path }) => path.startsWith("/posts/feed"));
  expect(feedReads().map(({ path }) => path)).toEqual(["/posts/feed"]);

  // Page Down and Page Up move from post to post. The next page is held,
  // so Page Down on the last post of the first page waits for it.
  let answer = () => {};
  const answered = new Promise<void>((resolve) => {
    answer = resolve;
  });
  let reading = () => {};
  const read = new Promise<void>((resolve) => {
    reading = resolve;
  });
  await page.route(
    (url) => url.pathname === "/posts/feed" && url.searchParams.has("cursor"),
    async (route) => {
      reading();
      await answered;
      await route.fallback();
    },
    { times: 1 },
  );
  const post = (n: number) => feed.locator(`[role="article"][aria-posinset="${n}"]`);
  await expect(page.getByRole("feed", { name: text("feed.label") })).toBeAttached();
  await expect(post(1)).toHaveAccessibleName(`${ada.profile.name}, Ada, newest.`);
  await expect(post(1)).toHaveAttribute("aria-setsize", "-1");
  await page.getByRole("button", { name: text("feed.ruleOpen") }).focus();
  await page.keyboard.press("Tab");
  await page.keyboard.press("PageDown");
  await expect(post(2)).toBeFocused();
  await page.keyboard.press("PageUp");
  await expect(post(1)).toBeFocused();
  // A key the list does not act on stays the browser's: Page Up on the
  // first post, and Page Down with Shift, which extends a selection.
  await page.evaluate(() => {
    window.addEventListener("keydown", (event) => {
      document.body.setAttribute(
        "data-key",
        `${event.key} ${event.defaultPrevented ? "taken" : "left"}`,
      );
    });
  });
  for (const [press, key] of [
    ["PageUp", "PageUp"],
    ["Shift+PageDown", "PageDown"],
  ] as const) {
    await page.keyboard.press(press);
    await expect(page.locator("body")).toHaveAttribute("data-key", `${key} left`);
    await expect(post(1)).toBeFocused();
  }
  for (let n = 2; n <= PAGE; n++) {
    await page.keyboard.press("PageDown");
    await expect(post(n)).toBeFocused();
  }
  // The end of the list is in view, and nobody asked for more.
  await expect(feed.getByRole("button", { name: text("timeline.loadMore") })).toBeInViewport();
  expect(feedReads()).toHaveLength(1);
  await page.keyboard.press("PageDown");
  await read;
  await expect(post(PAGE)).toBeFocused();
  answer();
  await expect(post(PAGE + 1)).toBeFocused();
  await page.keyboard.press("PageDown");
  await expect(post(PAGE + 2)).toBeFocused();
  await expect(post(PAGE + 2)).toContainText("The oldest post, from Ada.");
  await expect(post(PAGE + 2)).toHaveAttribute("aria-setsize", String(PAGE + 2));
  const mark = feed.getByTestId("timeline-mark");
  await expect(mark).toHaveText(text("feed.end"));
  // Control+Home leaves for the control before the list, Control+End for
  // the one Tab reaches after it: with every page read, the tab bar, which
  // Tab reaches by wrapping round.
  await page.keyboard.press("Control+Home");
  await expect(page.getByRole("button", { name: text("feed.ruleOpen") })).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Control+End");
  await expect(page.getByRole("tab", { selected: true })).toBeFocused();
  const older = feed.getByRole("button", { name: text("timeline.loadMore") });
  expect(feedReads().map(({ path }) => path)).toEqual([
    "/posts/feed",
    expect.stringMatching(/^\/posts\/feed\?cursor=/),
  ]);
  await expect(older).toHaveCount(0);
  await shoot(page, "feed with two authors");
  // 22 posts of five stops each (byline, like, comments, share, report), the
  // refresh button and the tab bar. Tab still stops at every control; Page
  // Down is the way past a post.
  await walkScreen(page, "feed", 130);

  // A new post shows after a refresh.
  await writePost(ben.page, "Ben, after the refresh.");
  await expect(feedPost(page, "Ben, after the refresh.")).toHaveCount(0);
  await page.getByRole("button", { name: text("feed.refresh") }).click();
  await expect(feedPost(page, "Ben, after the refresh.")).toBeVisible();
  await expect(mark.or(feed.getByText(/^(Ada|Ben), (newest|after the refresh)\.$/))).toHaveText([
    "Ben, after the refresh.",
    text("feed.endBefore"),
    "Ada, newest.",
  ]);
});

test("a post its author deleted stays until the feed reads again, then is gone", async ({
  page,
  newContext,
  shoot,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  await signedInAccount(page);
  await openAccountPage(page, ada.profile.handle);
  await follow(page, ada.profile);
  await writePost(ada.page, "A post that stays.");
  await writePost(ada.page, "A post its author deletes.");
  await openApp(page);
  await openFeed(page);
  await expect(feedPost(page, "A post its author deletes.")).toBeVisible();

  await deleteNewestPost(ada.page, "A post its author deletes.");
  // The app README, Known gaps: a post deleted elsewhere stays until the next read.
  await expect(feedPost(page, "A post its author deletes.")).toBeVisible();
  await page.getByRole("button", { name: text("feed.refresh") }).click();
  await expect(feedPost(page, "A post its author deletes.")).toHaveCount(0);
  await expect(feedPost(page, "A post that stays.")).toBeVisible();
  await shoot(page, "feed after the deletion");
});

test("Enter on a byline and a tap on its initials open the author's page, and Tab stops at the byline once", async ({
  page,
  newContext,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  await signedInAccount(page);
  await openAccountPage(page, ada.profile.handle);
  await follow(page, ada.profile);
  await writePost(ada.page, "A post under Ada's initials.");
  await openApp(page);
  await openFeed(page);
  await expect(feedPost(page, "A post under Ada's initials.")).toBeVisible();

  // The initials are no second control: Tab passes the byline's link once.
  const link = page.getByTestId("home-feed").getByRole("link", {
    name: text("feed.openAuthor", {
      name: isolated(ada.profile.name),
      handle: isolated(ada.profile.handle),
    }),
  });
  await expect(link).toHaveCount(1);
  const name = await link.getAttribute("aria-label");
  const stops = await walkScreen(page, "feed with one byline");
  expect(stops.filter((stop) => stop === `link "${name}"`)).toHaveLength(1);
  // Nor are they a stop of their own, which a screen reader could not name:
  // the link is the next stop after the control before the list.
  await page.getByRole("button", { name: text("feed.ruleOpen") }).focus();
  // Enter opens the byline's link inside the app, at its address.
  await followLink(
    page,
    link,
    async () => {
      await page.keyboard.press("Tab");
      await expect(link).toBeFocused();
      await page.keyboard.press("Enter");
    },
    () => expectAccountPage(page, ada.profile.handle),
  );
  await page.goBack();
  await expect(feedPost(page, "A post under Ada's initials.")).toBeVisible();

  // A finger aims at the initials first.
  await page.getByTestId("byline-avatar").tap();
  await expectAccountPage(page, ada.profile.handle);
});
