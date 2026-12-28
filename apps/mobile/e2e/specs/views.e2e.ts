// Views: a reader has a post in its feed and a story in front of it, and the
// author alone reads how often each was viewed.

import type { Page } from "@playwright/test";
import { loadCrypto, publishStory, systemClock } from "@whitespace/crypto";
import { expect, test } from "../fixtures";
import {
  feedPost,
  follow,
  newProfile,
  openAccountPage,
  openApp,
  openFeed,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, ownAuthor, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** Turns the tab away and back, as a person who looks at another one: what was seen is reported then. */
async function lookAway(page: Page): Promise<void> {
  await page.evaluate(() => {
    for (const state of ["hidden", "visible"]) {
      Object.defineProperty(document, "visibilityState", { configurable: true, value: state });
      document.dispatchEvent(new Event("visibilitychange"));
    }
  });
}

test("a post in a feed and a story count as viewed, and only their author reads how often", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  await signedInAccount(page, newProfile("Rita Reader"));
  await openAccountPage(page, ada.profile.handle);
  await follow(page, ada.profile);
  const body = "Low tide at noon.";
  await writePost(ada.page, body);
  const account = await hubAccountOf(stack.hubUrl, ada.profile.handle);
  const [postId = ""] = await hubPostIds(stack.hubUrl, account);
  const { client, session } = await ownAuthor(ada.page, await loadCrypto(), stack);
  const story = session.signStory("Boats are out.", { language: "en", createdAt: systemClock() });
  expect(await publishStory({ client, story })).toEqual({ ok: true });

  // With reduced motion a story waits, so none ends while the test goes on.
  for (const one of [page, ada.page]) await one.emulateMedia({ reducedMotion: "reduce" });
  const sent = recordHubRequests(page);
  const reports = () =>
    sent
      .filter(({ path }) => path.includes("/views"))
      .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`);
  await openApp(page);
  await openFeed(page);
  await expect(feedPost(page, body)).toBeVisible();
  // Nothing goes out before the post was a second on screen, so the look away repeats.
  await expect(async () => {
    await lookAway(page);
    expect(reports()).toEqual(["POST /posts/views signed"]);
  }).toPass();
  await openApp(page, `/account-stories/${account}`);
  await expect(page.getByTestId("story")).toBeVisible();
  await expect(page.getByTestId("own-views")).toHaveCount(0);
  await expect(async () => {
    await lookAway(page);
    expect(reports()).toEqual(["POST /posts/views signed", "POST /stories/views signed"]);
  }).toPass();

  const views = ada.page.getByTestId("own-views");
  // The page reads the number when it opens, which can be before the hub wrote it.
  await expect(async () => {
    await openApp(ada.page, `/likes/${postId}`);
    await expect(views).toHaveText(text("views.count", { count: 1 }), { timeout: 2000 });
  }).toPass();
  await expect(ada.page.getByText(text("likers.private"))).toBeVisible();
  await expectNoHorizontalOverflow(ada.page, "likes and views of a post");
  await walkScreen(ada.page, "likes and views of a post");
  await expectAccessible(ada.page, "likes and views of a post");
  await shoot(ada.page, "likes and views of a post");
  await expect(async () => {
    await openApp(ada.page, `/account-stories/${account}`);
    await expect(views).toHaveText(text("views.count", { count: 1 }), { timeout: 2000 });
  }).toPass();
  await expect(ada.page.getByText(text("views.private"))).toBeVisible();
  await expectNoHorizontalOverflow(ada.page, "the own story with its views");
  await expectAccessible(ada.page, "the own story with its views");
  await shoot(ada.page, "the own story with its views");
});
