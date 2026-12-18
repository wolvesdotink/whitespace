// Likes: a reader likes and takes back a post of an account it follows,
// in the feed, and the author sees who likes the post and how many, on a
// list only the author reaches. Nobody else sees a number.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectWelcome,
  feedPost,
  follow,
  followLink,
  newProfile,
  openAccountPage,
  openApp,
  openFeed,
  openProfile,
  openTab,
  type Profile,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoDigits, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, recordHubRequests } from "../support/hub";
import { tabTo, walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

async function axe(page: Page, screen: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${screen} (${scheme})`);
  }
  await showScheme(page, null);
}

/**
 * Opens the menu of the own post with this text on the profile tab, the
 * only own post in these tests, and checks that it holds the way to who
 * likes the post above the deletion, and that the card holds no such way
 * while the menu is closed.
 */
async function openPostMenu(page: Page, body: string, locale: "en" | "de" = "en"): Promise<void> {
  await openProfile(page, locale);
  const timeline = page.getByTestId("own-timeline");
  await expect(timeline.getByText(body, { exact: true })).toBeVisible();
  await expect(
    timeline.getByRole("link", { name: text("likers.open", undefined, locale) }),
  ).toHaveCount(0);
  await timeline.getByRole("button", { name: text("postMenu.label", undefined, locale) }).click();
  const entries = timeline
    .getByTestId("post-menu")
    .getByRole("link")
    .or(timeline.getByTestId("post-menu").getByRole("button"));
  await expect(entries).toHaveText([
    text("likers.open", undefined, locale),
    text("postMenu.delete", undefined, locale),
  ]);
}

/**
 * Follows the link in the open menu of the own post to who likes it, with a
 * click, or with the keyboard: Tab from the menu's button to the link, then
 * Enter. Either way the app's router moves to the link's address, and the
 * page does not load again.
 */
async function followToLikers(
  page: Page,
  how: "click" | "keyboard",
  locale: "en" | "de" = "en",
): Promise<void> {
  const name = text("likers.open", undefined, locale);
  const link = page.getByTestId("own-timeline").getByRole("link", { name });
  await followLink(
    page,
    link,
    async () => {
      if (how === "click") {
        await link.click();
      } else {
        await page
          .getByTestId("own-timeline")
          .getByRole("button", { name: text("postMenu.label", undefined, locale) })
          .focus();
        await tabTo(page, new RegExp(`^link "${name}"$`), 1);
        await page.keyboard.press("Enter");
      }
    },
    () =>
      expect(
        page.getByRole("heading", { name: text("likers.title", undefined, locale) }),
      ).toBeVisible(),
  );
}

test("a reader likes and takes back a post in the feed, and only its author sees who and how many @desktop", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  const reader = await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, ada.profile.handle);
  await follow(page, ada.profile);
  const body = "A post worth a like.";
  await writePost(ada.page, body);
  const adaAccount = await hubAccountOf(stack.hubUrl, ada.profile.handle);
  const [postId] = await hubPostIds(stack.hubUrl, adaAccount);
  if (postId === undefined) throw new Error("the hub holds no post of Ada's");

  // The reader's feed: one read of its likes for the page, and the control
  // a toggle that is not pressed.
  const sent = recordHubRequests(page);
  await openApp(page);
  await openFeed(page);
  await expect(feedPost(page, body)).toBeVisible();
  const feed = page.getByTestId("home-feed");
  const like = feed.getByRole("button", { name: text("like.toggle"), exact: true });
  await expect(like).toHaveAttribute("aria-pressed", "false");
  const likeBox = await like.boundingBox();
  expect(likeBox?.width).toBeGreaterThanOrEqual(44);
  expect(likeBox?.height).toBeGreaterThanOrEqual(44);
  await shoot(page, "feed with a post to like");

  await like.click();
  await expect(like).toHaveAttribute("aria-pressed", "true");
  await expectAnnounced(page, "announcements", text("like.added"));
  await shoot(page, "feed with a liked post");
  await walkScreen(page, "feed with a liked post");
  await axe(page, "feed with a liked post");
  // A reader's view holds no number: not in the post, its control or a name.
  await expectNoDigits(feed.getByTestId("like-control"), "the like control", []);
  const likes = () =>
    sent
      .filter(({ path }) => path.startsWith("/social/post-likes"))
      .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`);
  expect(likes()).toEqual([
    `GET /social/post-likes?post_ids=${postId} signed`,
    `PUT /social/post-likes/${postId} signed`,
  ]);

  // The author's list shows the reader and the total, newest like first.
  await openPostMenu(ada.page, body);
  await shoot(ada.page, "profile with the post's menu open");
  await walkScreen(ada.page, "profile with the post's menu open");
  await axe(ada.page, "profile with the post's menu open");
  // Escape closes the menu from inside it, and focus goes to its button.
  const options = ada.page
    .getByTestId("own-timeline")
    .getByRole("button", { name: text("postMenu.label") });
  await options.focus();
  await tabTo(ada.page, new RegExp(`^link "${text("likers.open")}"$`), 1);
  await ada.page.keyboard.press("Escape");
  await expect(ada.page.getByTestId("post-menu")).toHaveCount(0);
  await expect(options).toHaveAttribute("aria-expanded", "false");
  await expect(options).toBeFocused();
  await ada.page.keyboard.press("Enter");
  await expect(options).toHaveAttribute("aria-expanded", "true");
  await followToLikers(ada.page, "keyboard");
  const list = ada.page.getByTestId("people-timeline");
  await expect(list.getByText(text("likers.total", { count: 1 }), { exact: true })).toBeVisible();
  await expect(list.getByText(text("likers.private"))).toBeVisible();
  await expect(list.getByText(reader.name, { exact: true })).toBeVisible();
  await shoot(ada.page, "who likes the post");
  await walkScreen(ada.page, "who likes the post");
  await axe(ada.page, "who likes the post");
  // Back on the profile, the menu is closed and focus is on its button.
  await ada.page.getByRole("button", { name: text("common.back") }).click();
  await expect(options).toBeVisible();
  await expect(options).toHaveAttribute("aria-expanded", "false");
  await expect(ada.page.getByTestId("post-menu")).toHaveCount(0);
  await expect(options).toBeFocused();

  // Taking the like back.
  await like.click();
  await expect(like).toHaveAttribute("aria-pressed", "false");
  await expectAnnounced(page, "announcements", text("like.removed"));
  expect(likes()).toEqual([
    `GET /social/post-likes?post_ids=${postId} signed`,
    `PUT /social/post-likes/${postId} signed`,
    `DELETE /social/post-likes/${postId} signed`,
  ]);
  expect(sent.filter(({ path }) => path.endsWith("/likers"))).toEqual([]);

  // The author's list, opened again by its address, holds no one.
  await openApp(ada.page, `/likes/${postId}`);
  await expect(list.getByText(text("likers.emptyTitle"), { exact: true })).toBeVisible();
  await expect(list.getByTestId("likers-total")).toHaveCount(0);
  await expect(list.getByText(reader.name, { exact: true })).toHaveCount(0);
  await expect(list.getByText(text("likers.emptyBody"))).toBeVisible();
  await shoot(ada.page, "who likes the post, no one");

  // After a reload the reader's feed reads the hub again: not liked.
  await openApp(page);
  await openFeed(page);
  await expect(like).toHaveAttribute("aria-pressed", "false");
});

test.describe("likes in German", () => {
  test.use({ locale: "de-DE" });
  const de = "de" as const;

  async function germanAccount(page: Page, profile: Profile): Promise<void> {
    await openApp(page);
    await expectWelcome(page, de);
    await createAccount(page, de);
    await confirmRecovery(page, de);
    await chooseProfile(page, profile, de);
  }

  test("the like control and the author's list read in German and fit 360 wide", async ({
    page,
    newContext,
    shoot,
  }) => {
    const author = newProfile("Jördis Übermaß-Beispielname");
    const authorPage = await (await newContext()).newPage();
    await germanAccount(authorPage, author);
    const body = "Ein Beitrag, der gefallen soll: äöüß.";
    await openTab(authorPage, "tabs.create", de);
    await authorPage.getByTestId("compose-text").fill(body);
    await authorPage
      .getByTestId("compose")
      .getByRole("button", { name: text("compose.post", undefined, de), exact: true })
      .click();
    await expect(authorPage.getByTestId("own-timeline").getByText(body)).toBeVisible({
      timeout: 20_000,
    });

    const reader = newProfile("Konstantin Leserin-Musterfrau");
    await germanAccount(page, reader);
    await openAccountPage(page, author.handle);
    const like = page
      .getByTestId("account-timeline")
      .getByRole("button", { name: text("like.toggle", undefined, de), exact: true });
    await expect(like).toHaveAttribute("aria-pressed", "false");
    await like.click();
    await expect(like).toHaveAttribute("aria-pressed", "true");
    await expectAnnounced(page, "announcements", text("like.added", undefined, de));
    await expectNoHorizontalOverflow(page, "account page with a like");
    await shoot(page, "account page with a like");

    // The author's own post on the profile offers the list in its menu, and no heart.
    await openPostMenu(authorPage, body, de);
    await expect(authorPage.getByTestId("own-timeline").getByTestId("like-control")).toHaveCount(0);
    await expectNoHorizontalOverflow(authorPage, "profile with the post's menu open");
    await shoot(authorPage, "profile with the post's menu open");

    await followToLikers(authorPage, "click", de);
    const list = authorPage.getByTestId("people-timeline");
    await expect(
      list.getByText(text("likers.total", { count: 1 }, de), { exact: true }),
    ).toBeVisible();
    await expect(list.getByText(reader.name, { exact: true })).toBeVisible();
    await expect(authorPage).toHaveTitle(text("likers.title", undefined, de));
    await expectNoHorizontalOverflow(authorPage, "who likes the post");
    await shoot(authorPage, "who likes the post");

    // Taken back, the list holds no one, and the line on whom it is for
    // stands alone under the title.
    await like.click();
    await expect(like).toHaveAttribute("aria-pressed", "false");
    await openApp(authorPage, new URL(authorPage.url()).pathname);
    await expect(
      list.getByText(text("likers.emptyTitle", undefined, de), { exact: true }),
    ).toBeVisible();
    await expect(list.getByTestId("likers-total")).toHaveCount(0);
    await expect(list.getByText(text("likers.private", undefined, de))).toBeVisible();
    await expectNoHorizontalOverflow(authorPage, "who likes the post, no one");
    await shoot(authorPage, "who likes the post, no one");
  });
});
