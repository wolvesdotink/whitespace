// Stories: an author in the test's process publishes two text stories, and
// a reader opens the author's page, opens the stories from its header,
// reads both by keyboard and comes back to the page after the last. A
// follower finds the author in the story row above the feed.

import type { Page } from "@playwright/test";
import { createApiClient } from "@whitespace/api-client";
import { loadCrypto, publishStory, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import type { Stack } from "../harness/stack";
import {
  appReady,
  expectAccountPage,
  follow,
  followLink,
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openFeed,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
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

const WORDS = ["Fog over the harbour this morning.", "The fog lifted. Boats are out."] as const;

/** A new author with a story of each of `texts`, and the texts as the viewer orders them. */
async function published(stack: Stack, texts: readonly string[]) {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const authorProfile = newProfile("Ada Author");
  const author = await imageAuthor(crypto, hub, authorProfile);
  const wordsOf = new Map<string, string>();
  for (const words of texts) {
    const story = author.session.signStory(words, { language: "en", createdAt: systemClock() });
    expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });
    wordsOf.set(story.storyIdText, words);
  }
  // The hub lists them newest first, by publication time and then by id;
  // the viewer shows them the other way round.
  const listed = await createApiClient({ baseUrl: stack.hubUrl }).get(
    "/stories/by-account/{account}",
    { path: { account: author.account } },
  );
  if (!listed.ok) throw new Error("the hub did not list the stories");
  const inOrder = listed.data.stories.map((entry) => wordsOf.get(entry.story_id) ?? "").reverse();
  return { author, authorProfile, inOrder };
}

/** A real finger over the story, which the browser may take for its own scrolling. */
async function swipe(page: Page, dx: number, dy: number): Promise<void> {
  const box = await page.getByTestId("story").boundingBox();
  if (box === null) throw new Error("the story is not laid out");
  const from = { x: box.x + box.width / 2 - dx / 2, y: box.y + box.height / 2 - dy / 2 };
  const cdp = await page.context().newCDPSession(page);
  const send = (type: "touchStart" | "touchMove" | "touchEnd", part: number) =>
    cdp.send("Input.dispatchTouchEvent", {
      type,
      touchPoints: type === "touchEnd" ? [] : [{ x: from.x + dx * part, y: from.y + dy * part }],
    });
  await send("touchStart", 0);
  for (let step = 1; step <= 10; step += 1) await send("touchMove", step / 10);
  await send("touchEnd", 1);
  await cdp.detach();
}

test("a reader opens an account's stories from its page, reads them by keyboard and comes back after the last @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  const { author, authorProfile, inOrder } = await published(stack, WORDS);
  const [one = "", two = ""] = inOrder;
  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, authorProfile.handle);
  const link = page.getByTestId("account-header").getByRole("link", { name: text("stories.open") });
  await expect(link).toHaveAttribute("href", `/account-stories/${author.account}`);
  await shoot(page, "account page with the way to stories");
  await walkScreen(page, "account page with the way to stories");
  await axe(page, "account page with the way to stories");
  // With reduced motion the viewer starts paused, so no story moves on
  // while the walk below reads the screen.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const sent = recordHubRequests(page);
  await followLink(
    page,
    link,
    () => link.click(),
    () => expect(page.getByTestId("story")).toBeVisible(),
  );

  const story = page.getByTestId("story");
  await expect(page.getByRole("heading", { name: authorProfile.name })).toBeVisible();
  await expect(story.getByText(one, { exact: true })).toBeVisible();
  await expect(page.getByTestId("story-time")).toContainText(
    text("stories.published", { ago: text("stories.justNow") }),
  );
  await expect(page).toHaveTitle(text("stories.title"));
  await expect(page.getByTestId("stories-failed")).toHaveCount(0);
  await expect(page.getByRole("button", { name: text("stories.play") })).toBeVisible();
  await expectNoHorizontalOverflow(page, "stories");
  await shoot(page, "stories");
  await walkScreen(page, "stories");
  await axe(page, "stories");

  // Next by keyboard: focus stays on it, and the change is announced.
  const next = page.getByRole("button", { name: text("stories.next") });
  await tabTo(page, new RegExp(`^button "${text("stories.next")}"$`));
  await page.keyboard.press("Enter");
  await expect(story.getByText(two, { exact: true })).toBeVisible();
  await expect(next).toBeFocused();
  await expectAnnounced(
    page,
    "announcements",
    text("stories.shown", { ago: text("stories.justNow") }),
  );
  // Previous to the first story turns itself off and hands focus to Next.
  const previous = page.getByRole("button", { name: text("stories.previous") });
  await previous.focus();
  await page.keyboard.press("Enter");
  await expect(story.getByText(one, { exact: true })).toBeVisible();
  await expect(previous).toBeDisabled();
  await expect(next).toBeFocused();

  // The viewer read the profile and the list once, unsigned, and reading
  // sent nothing.
  expect(
    sent.map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`),
  ).toEqual([
    `GET /profiles/by-account/${author.account} unsigned`,
    `GET /stories/by-account/${author.account} unsigned`,
  ]);

  // After the last story the viewer closes, back on the page it came from.
  await page.keyboard.press("Enter");
  await expect(story.getByText(two, { exact: true })).toBeVisible();
  await page.keyboard.press("Enter");
  await expectAccountPage(page, authorProfile.handle);
  expect(new URL(page.url()).pathname).toBe(`/u/${authorProfile.handle}`);
});

test("a finger swipes from one story to the next and back, scrolls a long text, and closes the viewer", async ({
  page,
  stack,
}) => {
  const long = Array.from({ length: 120 }, (_, i) => `Line ${i} of the harbour log.`).join("\n");
  const { authorProfile, inOrder } = await published(stack, [WORDS[0], long]);
  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, authorProfile.handle);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page
    .getByTestId("account-header")
    .getByRole("link", { name: text("stories.open") })
    .click();
  const shows = (words = "") =>
    expect(page.getByTestId("story").getByText(words, { exact: true })).toBeVisible();
  const [one, two] = inOrder;
  await shows(one);
  await swipe(page, -160, 0);
  await shows(two);
  await swipe(page, 160, 0);
  await shows(one);
  if (one !== long) await swipe(page, -160, 0);
  await shows(long);

  // The browser scrolls it both ways, and the viewer stays.
  const line = page.getByTestId("story").getByText(long, { exact: true });
  const top = async () => (await line.boundingBox())?.y ?? 0;
  const before = await top();
  await swipe(page, 0, -300);
  // It glides on after the finger left, so two looks in a row must agree.
  let scrolled = before;
  const rests = async () => {
    const last = scrolled;
    scrolled = await top();
    return scrolled === last && scrolled < before - 200;
  };
  await expect.poll(rests).toBe(true);
  await swipe(page, 0, 150);
  await expect.poll(top).toBeGreaterThan(scrolled + 50);
  await shows(long);

  await swipe(page, one === long ? -160 : 160, 0);
  await shows(WORDS[0]);
  await swipe(page, 0, 160);
  await expectAccountPage(page, authorProfile.handle);
  expect(new URL(page.url()).pathname).toBe(`/u/${authorProfile.handle}`);
});

test("a follower opens an account's new story from the row above the feed, and the preview stays opened, also after a reload", async ({
  page,
  stack,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const authorProfile = newProfile("Ada Author");
  const author = await imageAuthor(crypto, hub, authorProfile);
  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, authorProfile.handle);
  await follow(page, authorProfile);
  const words = WORDS[0];
  const story = author.session.signStory(words, { language: "en", createdAt: systemClock() });
  expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });

  const sent = recordHubRequests(page);
  await openApp(page);
  await openFeed(page);
  const row = page.getByRole("list", { name: text("storyRow.label") });
  const previewAs = (id: "storyRow.openNew" | "storyRow.open") =>
    row
      .getByRole("listitem")
      .getByRole("button", { name: text(id, { name: isolated(authorProfile.name) }), exact: true });
  const preview = previewAs("storyRow.openNew");
  const opened = previewAs("storyRow.open");
  await expect(preview).toBeVisible();
  await expect(row.getByRole("listitem")).toHaveCount(1);
  await expectNoHorizontalOverflow(page, "feed with the story row");
  await shoot(page, "feed with the story row");
  await walkScreen(page, "feed with the story row");
  await axe(page, "feed with the story row");

  // Paused, so the one story does not end by its reading time and close
  // the viewer under the steps below.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await preview.click();
  await expect(page.getByTestId("story").getByText(words, { exact: true })).toBeVisible();
  expect(new URL(page.url()).pathname).toBe(`/account-stories/${author.account}`);
  const heart = page.getByRole("button", { name: text("like.toggle"), exact: true });
  await expect(heart).toHaveAttribute("aria-pressed", "false");
  await heart.click();
  await expectAnnounced(page, "announcements", text("storyLike.added"));
  await axe(page, "a liked story");
  await page.getByRole("button", { name: text("stories.close") }).click();
  await expect(opened).toBeVisible();
  expect(new URL(page.url()).pathname).toBe("/");
  await shoot(page, "feed with an opened story");

  // Opening the story and coming back read no row: a read then would let
  // the hub time the viewing. A refresh after it is the fence: a read on
  // coming back would have gone out before the refresh's feed page was
  // answered, so the page sent two signed row reads, one with each first
  // page of the feed, and no third.
  const refreshed = page.waitForResponse(
    (response) => new URL(response.url()).pathname === "/posts/feed",
  );
  await page.getByRole("button", { name: text("feed.refresh") }).click();
  await refreshed;
  const rowReads = () =>
    sent
      .filter(({ path }) => path === "/stories/following")
      .map(({ method, signed }) => `${method} ${signed ? "signed" : "unsigned"}`);
  await expect.poll(rowReads).toEqual(["GET signed", "GET signed"]);
  await expect(opened).toBeVisible();

  // Only this device remembers it: it is still opened after a reload, and
  // no request is of a kind this test sent before the device remembered.
  await page.reload();
  await appReady(page);
  await openFeed(page);
  await expect(opened).toBeVisible();
  await opened.click();
  await expect(heart).toHaveAttribute("aria-pressed", "true");
  // Its address alone, without the feed, shows the like too.
  await page.reload();
  await appReady(page);
  await expect(heart).toHaveAttribute("aria-pressed", "true");
  expect(new URL(page.url()).href).not.toContain(story.storyIdText);
  expect(
    new Set(
      sent.map(({ method, path }) => {
        const named = path
          .replace(author.account, "{account}")
          .replace(story.storyIdText, "{story}");
        return `${method} ${named.replace(/\/(accounts|by-account)\/[0-9a-f]{32}/, "/$1/{own}")}`;
      }),
    ),
  ).toEqual(
    new Set([
      "GET /identity/accounts/{own}/keys",
      "GET /directory/accounts/{own}/root-key",
      "GET /directory/hub-keys",
      "GET /identity/openers",
      // With each start: whether somebody asks for the account by email.
      "GET /identity/accounts/{own}/recovery",
      "GET /notifications/push",
      "GET /notifications/mine",
      "GET /identity/reading-pass",
      "GET /posts/feed",
      "GET /stories/following",
      "GET /social/blocks?limit=100",
      "GET /social/story-likes",
      "PUT /social/story-likes/{story}",
      // The story row's names, and the viewer's.
      "GET /profiles/by-account?account={account}",
      "GET /profiles/by-account/{account}",
      "GET /stories/by-account/{account}",
      // With each first page of the feed, whatever was opened.
      "GET /stories/by-account/{own}",
      "GET /directory/accounts/{account}/root-key",
    ]),
  );
});
