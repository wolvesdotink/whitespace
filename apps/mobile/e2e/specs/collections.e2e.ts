// Somebody finds a collection above the topics in Explore and reads its
// posts in the order the curator gave them, with their own among them, and
// no signed request names the collection. The notification leads them to
// their collections; there they take the post out, and it is gone for every
// reader while the other posts stay.

import { loadCrypto, type StaffKey, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { test as base, expect } from "../fixtures";
import {
  newProfile,
  openAccount,
  openApp,
  openProfile,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds, ownerOf, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

/** A hub of this file's own, whose first owner, a key made here, chooses the posts. */
const test = base.extend<object, { ownerKey: StaffKey }>({
  ownerKey: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => use((await loadCrypto()).generateStaffKey()),
    { scope: "worker" },
  ],
  hubEnv: [
    async ({ ownerKey }, use) => use({ WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText }),
    { scope: "worker" },
  ],
  // The notifications module tells an author of a collection in its handler.
  hubHandlers: [true, { scope: "worker" }],
});

const MINE = "Fog on the canal.";
const OTHERS = ["The lake at six.", "Nobody on the pier.", "Ducks, still asleep."];
const TITLE = { en: "Quiet water", de: "Stilles Wasser" };
const SENTENCE = { en: "Lakes before the day begins.", de: "Seen, bevor der Tag beginnt." };

test("a reader opens a collection from Explore, and an author takes their post out of it @desktop", async ({
  page,
  stack,
  ownerKey,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const profile = await signedInAccount(page);
  await writePost(page, MINE);
  const [mine] = await hubPostIds(stack.hubUrl, await hubAccountOf(stack.hubUrl, profile.handle));
  if (mine === undefined) throw new Error("the hub holds no post of the reader");
  const posts: string[] = [];
  for (const body of OTHERS) {
    const sent = await (await imageAuthor(crypto, hub, newProfile("Ada"))).publish(body, []);
    if (sent.kind !== "published") throw new Error("the hub did not publish the post");
    posts.push(sent.postId);
  }
  // Second of four, so neither the newest nor the oldest post comes first.
  posts.splice(1, 0, mine);
  const id = globalThis.crypto.randomUUID().replaceAll("-", "");
  const opened = await ownerOf(stack, ownerKey).owner.putCollection(id, {
    version: 0,
    title: TITLE,
    sentence: SENTENCE,
    ends_at: systemClock() + 7 * 86_400,
    posts,
  });
  if (!opened.ok) throw new Error(opened.error.message);

  await openApp(page, "/explore");
  const collections = page.getByTestId("explore-collections");
  await expect(collections.getByText(SENTENCE.en, { exact: true })).toBeVisible();
  await walkScreen(page, "explore with a collection");
  await expectAccessible(page, "explore with a collection");
  await expectNoHorizontalOverflow(page, "explore with a collection");
  await shoot(page, "explore with a collection");

  const requests = recordHubRequests(page);
  await collections
    .getByRole("link", { name: `${text("collections.open")}: ${TITLE.en}`, exact: true })
    .click();
  const timeline = page.getByTestId("collection-timeline");
  const shown = timeline.getByRole("article");
  const order = [OTHERS[0], MINE, OTHERS[1], OTHERS[2]];
  await expect(shown).toHaveCount(order.length);
  for (const [place, body] of order.entries()) {
    await expect(shown.nth(place)).toContainText(body ?? "");
  }
  await expect(page.getByRole("heading", { name: TITLE.en, exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page, "collection");
  await shoot(page, "collection");
  await walkScreen(page, "collection");
  await expectAccessible(page, "collection");
  expect(requests.filter(({ path }) => path.includes(id))).toEqual([
    { method: "GET", path: `/posts/collections/${id}`, signed: false },
  ]);

  await openApp(page, "/profile");
  await openAccount(page);
  await page.getByRole("link", { name: text("notifications.linkNew"), exact: true }).click();
  const notice = page.getByTestId("notification");
  await expect(
    notice.getByText(text("notifications.postCollected"), { exact: true }),
  ).toBeVisible();
  await notice.getByRole("link", { name: text("collections.mine.title") }).click();
  const list = page.getByTestId("own-collections-list");
  await expect(list.getByRole("heading", { name: TITLE.en, exact: true })).toBeVisible();
  await expect(page.getByTestId("own-collections-choice-now")).toBeVisible();
  await expectNoHorizontalOverflow(page, "own collections");
  await shoot(page, "own collections");
  await walkScreen(page, "own collections");
  await expectAccessible(page, "own collections");
  await list
    .getByRole("button", { name: `${text("collections.mine.takeOut")}: ${TITLE.en}`, exact: true })
    .click();
  await expect(list.getByText(text("collections.mine.none"), { exact: true })).toBeVisible();
  await expect(list).toBeFocused();

  await openApp(page, `/collection/${id}`);
  await expect(shown).toHaveCount(OTHERS.length);
  await expect(timeline.getByText(MINE, { exact: true })).toHaveCount(0);
  await openApp(page, "/profile");
  await openProfile(page);
  await expect(page.getByTestId("own-timeline").getByText(MINE, { exact: true })).toBeVisible();
});
