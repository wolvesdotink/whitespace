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

test("an image keeps its frame and blur until its bytes arrive, an altered copy says so, and the post below never moves", async ({
  page,
  stack,
  shoot,
}) => {
  const crypto = await loadCrypto();
  const profile = newProfile("Ida Hills");
  const author = await imageAuthor(
    crypto,
    { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") },
    profile,
  );
  const wide = scene(1280, 720, 0);
  const square = scene(1000, 1000, 4);
  const below = "The valley below.";
  const changed = "A copy that changes on its way.";
  const waiting = "A wide morning.";
  for (const [body, bytes, width, height, altText] of [
    [below, scene(800, 1000, 5), 800, 1000, "A valley in shade."],
    [changed, square, 1000, 1000, "A square view."],
    [waiting, wide, 1280, 720, "A wide view of the hills."],
  ] as const) {
    const result = await author.publish(body, [{ bytes, width, height, altText }]);
    expect(result.kind).toBe("published");
  }
  // The provider's answer for the wide image waits until the test lets it
  // through; the square image's bytes arrive with their last byte changed.
  let asked = false;
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => /\/v1\/objects\//.test(url.pathname),
    async (route) => {
      const id = new URL(route.request().url()).pathname.split("/").pop();
      if (id === crypto.contentIdText(square)) {
        const response = await route.fetch();
        const body = await response.body();
        body[body.length - 1] = (body[body.length - 1] ?? 0) ^ 1;
        await route.fulfill({ response, body });
        return;
      }
      if (id === crypto.contentIdText(wide)) {
        asked = true;
        await released;
      }
      await route.continue();
    },
  );

  await signedInAccount(page);
  await findByHandle(page, `@${profile.handle}`);
  await expectAccountPage(page, profile.handle);
  const timeline = page.getByTestId("account-timeline");
  await expect(timeline.getByText(waiting, { exact: true })).toBeVisible();
  await expect.poll(() => asked).toBe(true);
  // The wide photo's frame holds the hub's blur and no bytes yet.
  const photo = timeline.getByRole("img", { name: "A wide view of the hills.", exact: true });
  const sources = () =>
    photo.evaluate((element) => [...element.querySelectorAll("img")].map((img) => img.src));
  expect((await sources()).map((src) => src.split(":")[0])).toEqual(["data"]);
  await expect(timeline.getByText(text("image.failed.altered"))).toBeVisible();
  await expect(timeline.getByRole("button", { name: text("common.tryAgain") })).toHaveCount(0);
  const before = await timeline.getByText(below, { exact: true }).boundingBox();
  await shoot(page, "an image on its way and an altered one");
  await expectAccessible(page, "an image on its way and an altered one");

  release();
  await expectDrawn(page, "account-timeline", ["A wide view of the hills."]);
  expect(await timeline.getByText(below, { exact: true }).boundingBox()).toEqual(before);
  await shoot(page, "the image arrived");
});
