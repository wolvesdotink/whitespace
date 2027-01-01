// Posts with images as another account sees them: an author publishes from
// the test's process through the client's own `publishPost`, and the
// reader finds the posts on the author's page and in the feed, each image
// in its signed frame, named by its alt text, downloaded once from the
// hub's hosted provider and verified before it shows.
//
// A post with images is a post: the reader likes one and takes the like
// back with the control in its header, and its byline is a link to the
// author's page as on a text post. A new account that follows nobody
// sees the image of its own post on its profile, and the post's menu
// offers who likes it.
//
// The hosted provider answers on the hub's own origin, so the app calls the
// hub there too and the guard lets exactly those two origins through.

import type { Locator, Page, Request } from "@playwright/test";
import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { scene } from "@whitespace/crypto/test-png";
import { SMALLEST_AVIF } from "@whitespace/crypto/web-decoder";
import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  findByHandle,
  follow,
  followLink,
  isolated,
  newProfile,
  openApp,
  openFeed,
  openProfile,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ hubOrigin: "other" });

const ONE = "Morning on the ridge.";
const SET = "Three views from the walk.";

/**
 * Every object the page read whole from a provider, by its content id, in
 * order. A read that ends because the person left the screen, such as that
 * of a post in Explore, does not count: the next screen starts it again.
 */
function objectReads(page: Page): string[] {
  const reads: string[] = [];
  page.on("requestfinished", (request: Request) => {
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

/**
 * Whether the page draws the AVIF by which the app asks what the browser can.
 * If it did not, every photo would load at its full size and nobody would see why.
 */
function drawsAvif(page: Page): Promise<boolean> {
  return page.evaluate(async (file) => {
    const bytes = Uint8Array.from(atob(file), (char) => char.charCodeAt(0));
    const image = new Image();
    image.src = URL.createObjectURL(new Blob([bytes], { type: "image/avif" }));
    await image.decode();
    return image.naturalWidth === 8;
  }, SMALLEST_AVIF);
}

/** The card of the post whose text block is `body`: the innermost element that holds it and a control. */
function cardOf(list: Locator, body: string, control: Locator): Locator {
  return list
    .locator("div")
    .filter({ has: list.page().getByText(body, { exact: true }) })
    .filter({ has: control })
    .last();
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
  expect(await drawsAvif(page)).toBe(true);
  await timeline.getByRole("button", { name: text("image.previous") }).click();
  await timeline.getByRole("button", { name: text("image.previous") }).click();
  await expect(timeline.getByText(text("image.position", { position: 3, last: 3 }))).toBeVisible();
  await expectDrawn(page, "account-timeline", ["Sand hills under a clear sky."]);

  // Alone, the image is a layer over the page: Escape, Back and the button,
  // pressed twice too, close it, and focus is where it was. Dragged, the set
  // turns only.
  const enlarge = timeline.getByRole("button", { name: text("image.enlarge") }).last();
  const viewer = page.getByRole("dialog", { name: "Sand hills under a clear sky." });
  const address = page.url();
  await enlarge.click();
  await expect(viewer.getByRole("img")).toBeVisible();
  await shoot(page, "an image alone");
  await expectAccessible(page, "an image alone");
  await page.keyboard.press("Escape");
  await expect(viewer).toHaveCount(0);
  await expect(enlarge).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(viewer).toBeVisible();
  await page.goBack();
  await expect(viewer).toHaveCount(0);
  await expect(enlarge).toBeFocused();
  await page.keyboard.press("Enter");
  await viewer.getByRole("button", { name: text("image.close") }).evaluate((close) => {
    for (let press = 0; press < 2; press += 1)
      close.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
  await expect(viewer).toHaveCount(0);
  await expect(enlarge).toBeFocused();
  expect(page.url()).toBe(address);
  const area = await enlarge.boundingBox();
  if (area === null) throw new Error("the image is not laid out");
  await page.mouse.move(area.x + 10, area.y + 40);
  await page.mouse.down();
  await page.mouse.move(area.x + area.width - 10, area.y + 40, { steps: 5 });
  await page.mouse.up();
  await expect(timeline.getByText(text("image.position", { position: 2, last: 3 }))).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await timeline.getByRole("button", { name: text("image.next") }).click();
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

  // The post with one image is liked and taken back with the control in
  // its footer, under its text and image.
  const like = cardOf(feed, ONE, page.getByTestId("like-control")).getByRole("button", {
    name: text("like.toggle"),
    exact: true,
  });
  await expect(like).toHaveAttribute("aria-pressed", "false");
  const photo = feed.getByRole("img", { name: "Green hills under a pale sun.", exact: true });
  const likeBox = await like.boundingBox();
  const photoBox = await photo.boundingBox();
  if (likeBox === null || photoBox === null)
    throw new Error("the post's control or image is not laid out");
  expect(likeBox.y).toBeGreaterThanOrEqual(photoBox.y + photoBox.height);
  await like.click();
  await expect(like).toHaveAttribute("aria-pressed", "true");
  await expectAnnounced(page, "announcements", text("like.added"));
  await shoot(page, "feed with a liked image post");
  await walkScreen(page, "feed with a liked image post");
  await expectAccessible(page, "feed with a liked image post");
  await like.click();
  await expect(like).toHaveAttribute("aria-pressed", "false");
  await expectAnnounced(page, "announcements", text("like.removed"));

  // The store shared by both screens fetched each image at most once.
  expect(reads.length).toBeGreaterThanOrEqual(4);
  expect(new Set(reads).size, `objects read twice: ${reads.join(", ")}`).toBe(reads.length);

  // The byline of an image post is the link of a text post: Tab stops at
  // it after the story tile, and Enter opens the author's page
  // inside the app, at the link's address.
  const byline = cardOf(feed, ONE, page.getByTestId("like-control")).getByRole("link", {
    name: text("feed.openAuthor", {
      name: isolated(profile.name),
      handle: isolated(profile.handle),
    }),
  });
  await expect(byline).toHaveCount(1);
  await page.getByRole("button", { name: text("feed.ruleOpen") }).focus();
  await followLink(
    page,
    byline,
    async () => {
      await page.keyboard.press("Tab");
      await expect(byline).toBeFocused();
      await page.keyboard.press("Enter");
    },
    () => expectAccountPage(page, profile.handle),
  );
});

test("a new account that follows nobody sees the image of its own post, and its menu", async ({
  page,
  stack,
  shoot,
}) => {
  const crypto = await loadCrypto();
  await signedInAccount(page);
  const mine = "My own view of the ridge.";
  const own = await (await ownAuthor(page, crypto, stack)).publish(mine, [
    { bytes: scene(800, 1000, 6), width: 800, height: 1000, altText: "A ridge in evening light." },
  ]);
  expect(own.kind).toBe("published");
  // A new start reads the own posts with the one published meanwhile. The
  // feed comes first and is empty: the hub sends no key certificate with
  // a page without posts.
  await openApp(page);
  await openFeed(page);
  await expect(page.getByRole("button", { name: text("feed.emptyAction") })).toBeVisible();
  await openProfile(page);
  const profileTimeline = page.getByTestId("own-timeline");
  await expect(profileTimeline.getByText(mine, { exact: true })).toBeVisible();
  await expectDrawn(page, "own-timeline", ["A ridge in evening light."]);
  // The own post has no like control: its menu leads to who likes it,
  // above the deletion.
  await expect(profileTimeline.getByTestId("like-control")).toHaveCount(0);
  await profileTimeline.getByRole("button", { name: text("postMenu.label") }).click();
  const menu = profileTimeline.getByTestId("post-menu");
  await expect(menu.getByRole("link").or(menu.getByRole("button"))).toHaveText([
    text("likers.open"),
    text("postMenu.delete"),
  ]);
  await shoot(page, "own image post with its menu open");
  await walkScreen(page, "own image post with its menu open");
  await expectAccessible(page, "own image post with its menu open");
  await expectNoHorizontalOverflow(page, "own image post with its menu open");
});

test("an image keeps its frame and blur until its bytes arrive, an altered copy says so, a small one keeps its size, and the post below never moves", async ({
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
  const small = scene(64, 64, 7);
  const below = "The valley below.";
  const tiny = "A small badge.";
  const changed = "A copy that changes on its way.";
  const waiting = "A wide morning.";
  for (const [body, bytes, width, height, altText] of [
    [below, scene(800, 1000, 5), 800, 1000, "A valley in shade."],
    [tiny, small, 64, 64, "A small round badge."],
    [changed, square, 1000, 1000, "A square view."],
    [waiting, wide, 1280, 720, "A wide view of the hills."],
  ] as const) {
    const result = await author.publish(body, [{ bytes, width, height, altText }]);
    expect(result.kind).toBe("published");
  }
  // The provider's answers for the wide and the small image wait until
  // the test lets them through; the square image's bytes arrive with their
  // last byte changed.
  let asked = false;
  let askedSmall = false;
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
      if (id === crypto.contentIdText(small)) {
        askedSmall = true;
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
  await expect.poll(() => askedSmall).toBe(true);
  // The wide photo's frame holds the hub's blur and no bytes yet.
  const photo = timeline.getByRole("img", { name: "A wide view of the hills.", exact: true });
  const sources = () =>
    photo.evaluate((element) => [...element.querySelectorAll("img")].map((img) => img.src));
  expect((await sources()).map((src) => src.split(":")[0])).toEqual(["data"]);
  await expect(timeline.getByText(text("image.failed.altered"))).toBeVisible();
  await expect(timeline.getByRole("button", { name: text("common.tryAgain") })).toHaveCount(0);
  const before = await timeline.getByText(below, { exact: true }).boundingBox();
  const like = cardOf(timeline, waiting, page.getByTestId("like-control")).getByTestId(
    "like-control",
  );
  await expect(like).toHaveAccessibleName(text("like.toggle"));
  const likeBefore = await like.boundingBox();
  const badge = timeline.getByRole("img", { name: "A small round badge.", exact: true });
  const badgeBefore = await badge.boundingBox();
  await shoot(page, "an image on its way and an altered one");
  await expectAccessible(page, "an image on its way and an altered one");

  release();
  await expectDrawn(page, "account-timeline", [
    "A wide view of the hills.",
    "A small round badge.",
  ]);
  expect(await timeline.getByText(below, { exact: true }).boundingBox()).toEqual(before);
  expect(await like.boundingBox()).toEqual(likeBefore);
  expect(await badge.boundingBox()).toEqual(badgeBefore);
  // An image as large as its frame fills it, as before.
  const drawnBox = (frame: Locator) => frame.locator('img[src^="blob:"]').boundingBox();
  const wideBox = await drawnBox(photo);
  const wideFrame = await photo.boundingBox();
  if (wideBox === null || wideFrame === null || badgeBefore === null)
    throw new Error("a photo is not laid out");
  for (const side of ["x", "y", "width", "height"] as const)
    expect(wideBox[side]).toBeCloseTo(wideFrame[side], 0);
  // A small one is drawn at its own size, centred in its unchanged frame.
  const badgeBox = await drawnBox(badge);
  if (badgeBox === null) throw new Error("the small image is not laid out");
  expect(badgeBefore.width).toBeGreaterThan(4 * 64);
  expect(badgeBox.width).toBeCloseTo(64, 0);
  expect(badgeBox.height).toBeCloseTo(64, 0);
  expect(badgeBox.x + badgeBox.width / 2).toBeCloseTo(badgeBefore.x + badgeBefore.width / 2, 0);
  expect(badgeBox.y + badgeBox.height / 2).toBeCloseTo(badgeBefore.y + badgeBefore.height / 2, 0);
  // Around it the frame shows the hub's colour, not the blur of an image on its way.
  expect(
    await badge.evaluate((element) =>
      [...element.querySelectorAll("img")].map((img) => img.src.split(":")[0]),
    ),
  ).toEqual(["blob"]);
  await shoot(page, "the image arrived");
  await timeline.getByText(tiny, { exact: true }).scrollIntoViewIfNeeded();
  await badge.scrollIntoViewIfNeeded();
  await shoot(page, "a small image at its own size");
});
