// Posts with images as another account sees them: an author publishes from
// the test's process through the client's own `publishPost`, and the
// reader finds the posts on the author's page and in the feed, each image
// in its signed frame, named by its alt text, downloaded once from the
// hub's hosted provider and verified before it shows.
//
// The hosted provider answers on the hub's own origin, so the app calls the
// hub there too and the guard lets exactly those two origins through.

import type { Page, Request } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { scene } from "@whitespace/crypto/test-png";
import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  findByHandle,
  follow,
  newProfile,
  openFeed,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ hubOrigin: "other" });

const ONE = "Morning on the ridge.";
const SET = "Three views from the walk.";

/** Every object the page asked a provider for, by its content id, in order. */
function objectReads(page: Page): string[] {
  const reads: string[] = [];
  page.on("request", (request: Request) => {
    const match = /\/v1\/objects\/([^/?]+)$/.exec(new URL(request.url()).pathname);
    if (match?.[1] !== undefined) reads.push(match[1]);
  });
  return reads;
}

/** Waits until every image the list holds near the screen has drawn its decoded bytes. */
async function expectDrawn(page: Page, list: string, names: readonly string[]): Promise<void> {
  const scope = page.getByTestId(list);
  for (const name of names) {
    const photo = scope.getByRole("img", { name, exact: true });
    await expect(photo).toBeVisible();
    await expect
      .poll(() =>
        photo.evaluate((element) =>
          [...element.querySelectorAll("img")].some(
            (img) => img.complete && img.naturalWidth > 0 && img.src.startsWith("blob:"),
          ),
        ),
      )
      .toBe(true);
  }
}

test("another account's posts show their images on its page and in the feed, each fetched once @desktop", async ({
  page,
  stack,
  shoot,
}) => {
  // Two screens, each walked by Tab and checked by axe in both schemes.
  test.slow();
  const crypto = await loadCrypto();
  const profile = newProfile("Hana Hills");
  const author = await imageAuthor(
    crypto,
    { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") },
    profile,
  );
  const set = await author.publish(SET, [
    { bytes: scene(900, 900, 1), width: 900, height: 900, altText: "The sun low over dark hills." },
    { bytes: scene(1280, 720, 2), width: 1280, height: 720 },
    {
      bytes: scene(750, 1000, 3),
      width: 750,
      height: 1000,
      altText: "Sand hills under a clear sky.",
    },
  ]);
  expect(set.kind).toBe("published");
  const one = await author.publish(ONE, [
    {
      bytes: scene(800, 1000, 0),
      width: 800,
      height: 1000,
      altText: "Green hills under a pale sun.",
    },
  ]);
  expect(one.kind).toBe("published");

  await signedInAccount(page);
  // From here on the app is not loaded again, so its image store holds
  // what each screen fetched.
  const reads = objectReads(page);
  await findByHandle(page, `@${profile.handle}`);
  await expectAccountPage(page, profile.handle);
  const timeline = page.getByTestId("account-timeline");
  await expect(timeline.getByText(ONE, { exact: true })).toBeVisible();
  await expectDrawn(page, "account-timeline", ["Green hills under a pale sun."]);

  // A set shows one image and where it stands; the buttons move round it.
  await expect(timeline.getByText(text("image.position", { position: 1, last: 3 }))).toBeVisible();
  await expectDrawn(page, "account-timeline", ["The sun low over dark hills."]);
  await timeline.getByRole("button", { name: text("image.next") }).click();
  await expect(timeline.getByText(text("image.position", { position: 2, last: 3 }))).toBeVisible();
  // An image without alt text is named as one.
  await expectDrawn(page, "account-timeline", [text("timeline.imageWithoutAlt")]);
  await timeline.getByRole("button", { name: text("image.previous") }).click();
  await timeline.getByRole("button", { name: text("image.previous") }).click();
  await expect(timeline.getByText(text("image.position", { position: 3, last: 3 }))).toBeVisible();
  await expectDrawn(page, "account-timeline", ["Sand hills under a clear sky."]);
  await shoot(page, "account page with images");
  await walkScreen(page, "account page with images");
  await expectAccessible(page, "account page with images");
  await expectNoHorizontalOverflow(page, "account page with images");

  await follow(page, profile);
  await page
    .getByTestId("account-actions")
    .getByRole("button", { name: text("common.back") })
    .click();
  await openFeed(page);
  const feed = page.getByTestId("home-feed");
  await expect(feed.getByText(ONE, { exact: true })).toBeVisible();
  await expectDrawn(page, "home-feed", ["Green hills under a pale sun."]);
  await feed.getByText(SET, { exact: true }).scrollIntoViewIfNeeded();
  await expectDrawn(page, "home-feed", ["The sun low over dark hills."]);
  await feed.getByText(ONE, { exact: true }).scrollIntoViewIfNeeded();
  await shoot(page, "feed with images");
  await walkScreen(page, "feed with images");
  await expectAccessible(page, "feed with images");
  await expectNoHorizontalOverflow(page, "feed with images");

  // The store shared by both screens fetched each image at most once.
  expect(reads.length).toBeGreaterThanOrEqual(4);
  expect(new Set(reads).size, `objects read twice: ${reads.join(", ")}`).toBe(reads.length);
});
