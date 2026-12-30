// Publishing a story from the own profile, and deleting it: the writer says
// what expiry cannot promise, one press sends one signed story, the viewer
// opens on it, another account sees it, and after the deletion nobody does.
// A photo takes the text's place in the writer, and the copy the app makes
// of it reaches the viewer of another account, whom it mentions and who takes
// their name out.

import type { Page, Route } from "@playwright/test";
import { scene } from "@whitespace/crypto/test-png";
import { decodePng, encodeJpeg, jpegWithLocation } from "../../src/testing/nodePhotos";
import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  newProfile,
  openAccountPage,
  openProfile,
  openStoryWriter,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, isHubRequest, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

// The hosted provider that takes the photo's upload needs the hub at an
// origin of its own, as in the composer's photo spec.
test.use({ hubOrigin: "other" });

async function axe(page: Page, screen: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${screen} (${scheme})`);
  }
  await showScheme(page, null);
}

/** Holds the hub's answer to a published story until the returned function lets it through. */
async function holdStory(page: Page): Promise<() => void> {
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => isHubRequest(url) && url.pathname.startsWith("/stories/"),
    async (route: Route) => {
      if (route.request().method() !== "PUT") return route.fallback();
      await released;
      await route.continue();
    },
  );
  return release;
}

const WORDS = "First light over the harbour.";
const HILLS = "Hills under a pale sun, seen from the valley.";
const OVER = "Up here since six this morning.";

test("a person writes a text story, publishes it from the own profile, and deletes it after the question", async ({
  page,
  stack,
  newContext,
  shoot,
}) => {
  const reader = await secondAccount(newContext, newProfile("Rita Reader"));
  const profile = await signedInAccount(page, newProfile("Ada Author"));
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  // With reduced motion the viewer starts paused: the one story must not
  // end by its reading time, and close the viewer, between two steps on a
  // slow machine.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await reader.page.emulateMedia({ reducedMotion: "reduce" });
  await openProfile(page);
  await openStoryWriter(page);

  // The writer, before this device published a story: the sentences about
  // expiry stand above the field.
  const writer = page.getByTestId("story-writer");
  await expect(writer.getByRole("heading", { name: text("storyWriter.title") })).toBeVisible();
  await expect(page).toHaveTitle(text("storyWriter.title"));
  for (const part of ["screenshot", "provider", "meaning"] as const) {
    await expect(writer.getByText(text(`storyWriter.expiry.${part}`))).toBeVisible();
  }
  await page.getByTestId("story-text").fill(WORDS);
  await writer.getByRole("checkbox", { name: text("storyWriter.advertising") }).click();
  // The words stand as readers will see them, with the mark over them.
  await expect(page.getByTestId("story-preview-advertising")).toBeVisible();
  await expectNoHorizontalOverflow(page, "story writer");
  await shoot(page, "story writer");
  await walkScreen(page, "story writer");
  await axe(page, "story writer");

  const release = await holdStory(page);
  const sent = recordHubRequests(page);
  await writer.getByRole("button", { name: text("storyWriter.publish") }).click();
  await expect(writer.getByRole("button", { name: text("storyWriter.publishing") })).toBeDisabled();
  release();

  // The viewer opens on the new story, in place of the writer.
  const story = page.getByTestId("story");
  await expect(story.getByText(WORDS, { exact: true })).toBeVisible();
  expect(new URL(page.url()).pathname).toBe(`/account-stories/${account}`);
  await expectAnnounced(page, "announcements", text("storyWriter.published"));
  // The open viewer reads the story, and for its author how often it was viewed.
  const viewing = ["/stories/by-account/", "/stories/views"];
  expect(
    sent
      .filter(
        ({ path }) =>
          path.startsWith("/stories/") && !viewing.some((read) => path.startsWith(read)),
      )
      .map(({ method, signed }) => `${method} ${signed ? "signed" : "unsigned"}`),
  ).toEqual(["PUT signed"]);

  // Closing goes back to the profile, whose link now shows without a reload.
  await page.getByRole("button", { name: text("stories.close") }).click();
  const ownLink = page
    .getByTestId("profile-actions")
    .getByRole("link", { name: text("stories.open") });
  await expect(ownLink).toBeVisible();

  // Another account sees the link and the story.
  const reads = recordHubRequests(reader.page);
  await openAccountPage(reader.page, profile.handle);
  const readerLink = reader.page
    .getByTestId("account-header")
    .getByRole("link", { name: text("stories.open") });
  const readerStory = reader.page.getByTestId("story").getByText(WORDS, { exact: true });
  await readerLink.click();
  await expect(readerStory).toBeVisible();
  await expect(reader.page.getByTestId("story-advertising")).toBeInViewport();
  await expect(reader.page.getByRole("button", { name: text("stories.delete") })).toHaveCount(0);

  // Coming back to the page sends no read: the time between two reads
  // would tell the hub how long the reader looked. The page read once and
  // each opening of the viewer once.
  await reader.page.getByRole("button", { name: text("stories.close") }).click();
  await readerLink.click();
  await expect(readerStory).toBeVisible();
  expect(reads.filter(({ path }) => path.startsWith("/stories/by-account/"))).toHaveLength(3);

  // The author deletes it after the question.
  await ownLink.click();
  await expect(story.getByText(WORDS, { exact: true })).toBeVisible();
  await page.getByRole("button", { name: text("stories.delete") }).click();
  const question = page.getByTestId("confirm-question");
  await expect(question).toBeFocused();
  await expect(question).toHaveText(text("stories.deleteConfirm"));
  await shoot(page, "story delete question");
  await walkScreen(page, "story delete question");
  await axe(page, "story delete question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("stories.delete") })
    .click();
  // The last story is gone, so the profile shows again and says so.
  await expect(page.getByTestId("story-deleted")).toBeInViewport();
  await expect(ownLink).toHaveCount(0);
  await expectAnnounced(page, "announcements", text("stories.deleted"));

  // After a reload the other account's page reads the hub again: no link.
  const read = reader.page.waitForResponse((response) =>
    new URL(response.url()).pathname.startsWith("/stories/by-account/"),
  );
  await openAccountPage(reader.page, profile.handle);
  await read;
  await expectAccountPage(reader.page, profile.handle);
  await expect(
    reader.page.getByTestId("account-header").getByRole("link", { name: text("stories.open") }),
  ).toHaveCount(0);
});

test("a person publishes a photo as a story that mentions somebody, who sees it and takes their name out", async ({
  page,
  stack,
  newContext,
  shoot,
}) => {
  const reader = await secondAccount(newContext, newProfile("Rita Reader"));
  const profile = await signedInAccount(page, newProfile("Pat Painter"));
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await reader.page.emulateMedia({ reducedMotion: "reduce" });
  await openProfile(page);
  await openStoryWriter(page);
  const writer = page.getByTestId("story-writer");
  await page.getByTestId("story-text").fill(WORDS);

  // One photo as a phone's camera writes it, with the place it was taken:
  // the hub refuses the file itself, so only the app's copy can be published.
  const pixels = decodePng(scene(640, 480, 0));
  if (pixels === null) throw new Error("the scene did not decode");
  const buffer = Buffer.from(jpegWithLocation(encodeJpeg(pixels)));
  const add = writer.getByRole("button", { name: text("storyWriter.addPhoto") });
  const pick = async () => {
    const chooser = page.waitForEvent("filechooser");
    await add.focus();
    await page.keyboard.press("Enter");
    expect((await chooser).isMultiple()).toBe(false);
    await (await chooser).setFiles([{ name: "IMG_0042.jpg", mimeType: "image/jpeg", buffer }]);
  };
  const description = page.getByTestId("story-photo");
  await pick();
  await expect(description).toBeFocused();
  await expect(page.getByTestId("story-text")).toHaveCount(0);

  // Removing it brings the text back, and focus stays on the control's place.
  await writer.getByRole("button", { name: text("storyWriter.removePhoto") }).focus();
  await page.keyboard.press("Enter");
  await expect(add).toBeFocused();
  await expect(page.getByTestId("story-text")).toHaveValue(WORDS);

  await pick();
  await description.fill(HILLS);
  await page.getByTestId("story-words").fill(OVER);
  await writer.getByRole("button", { name: text("storyWriter.words.change") }).click();
  await writer.getByRole("button", { name: text("storyWriter.words.top"), exact: true }).click();
  await expect(page.getByTestId("story-preview-words")).toHaveText(OVER);
  // A handle that waits holds the story back; Enter asks whose it is.
  const publish = writer.getByRole("button", { name: text("storyWriter.publish") });
  await writer.getByRole("button", { name: text("storyWriter.mention.choose") }).click();
  await page.getByTestId("story-mention-handle").fill(`@${reader.profile.handle}`);
  await expect(publish).toBeDisabled();
  await expect(publish).toHaveAccessibleDescription(text("storyWriter.mention.open"));
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("story-mention")).toContainText("Rita Reader");
  await expect(
    writer.getByRole("button", { name: text("storyWriter.mention.remove") }),
  ).toBeFocused();
  await expectDrawn(page, "story-preview", HILLS);
  await writer.getByRole("checkbox", { name: text("storyWriter.advertising") }).click();
  await expectNoHorizontalOverflow(page, "story writer with a photo");
  await shoot(page, "story writer with a photo");
  await walkScreen(page, "story writer with a photo");
  await axe(page, "story writer with a photo");

  const release = await holdStory(page);
  await publish.click();
  await expect(writer.getByRole("button", { name: text("storyWriter.publishing") })).toBeDisabled();
  release();

  // The viewer opens on the published photo, in place of the writer.
  await expectDrawn(page, "story", HILLS);
  expect(new URL(page.url()).pathname).toBe(`/account-stories/${account}`);
  await expectAnnounced(page, "announcements", text("storyWriter.published"));
  const named = page.getByTestId("story-mention").getByRole("link");
  await expect(named).toContainText("Rita Reader");
  await shoot(page, "published photo story");
  // A small phone at 200 percent zoom.
  const size = page.viewportSize();
  if (size === null) throw new Error("no viewport");
  await page.setViewportSize({ width: 195, height: 422 });
  const small = page.getByTestId("story").getByRole("img", { name: HILLS, exact: true });
  await expect.poll(async () => (await small.boundingBox())?.height).toBeGreaterThan(200);
  await expect(small).toBeInViewport({ ratio: 0.5 });
  await expectNoHorizontalOverflow(page, "published photo story on a small screen");
  await page.setViewportSize(size);

  await openAccountPage(reader.page, profile.handle);
  await reader.page
    .getByTestId("account-header")
    .getByRole("link", { name: text("stories.open") })
    .click();
  await expectDrawn(reader.page, "story", HILLS);
  await expect(reader.page.getByTestId("story-advertising")).toBeInViewport();
  const over = reader.page.getByTestId("story-words").getByText(OVER, { exact: true });
  await expect(over).toBeVisible();
  await expectNoHorizontalOverflow(reader.page, "a photo story with words");
  await shoot(reader.page, "a photo story with words");
  await walkScreen(reader.page, "a photo story with words");
  await axe(reader.page, "a photo story with words");
  const more = reader.page.getByRole("button", { name: text("stories.more"), exact: true });
  await more.click();
  await reader.page.getByRole("button", { name: text("stories.words.hide") }).click();
  await expect(over).toHaveCount(0);
  await more.click();
  await reader.page.getByRole("button", { name: text("stories.words.show") }).click();

  // The mentioned person takes their name out: it is gone for the author too.
  const mention = reader.page.getByTestId("story-mention");
  await expect(mention.getByText(text("stories.mention.own"))).toBeVisible();
  await mention.getByRole("button", { name: text("stories.mention.end") }).click();
  await expect(reader.page.getByTestId("confirm-question")).toBeFocused();
  await shoot(reader.page, "taking a name out of a story");
  await walkScreen(reader.page, "taking a name out of a story");
  await axe(reader.page, "taking a name out of a story");
  await reader.page
    .getByTestId("confirm")
    .getByRole("button", { name: text("stories.mention.end") })
    .click();
  await expectAnnounced(reader.page, "announcements", text("stories.mention.ended"));
  await expect(mention).toHaveCount(0);
  await expect(named).toBeVisible();
  await page.reload();
  await expectDrawn(page, "story", HILLS);
  await expect(named).toHaveCount(0);

  // A tap on the words reaches the story under them, which was the last one.
  const box = await over.boundingBox();
  if (box === null) throw new Error("the words are not laid out");
  await reader.page.mouse.click(box.x + box.width - 2, box.y + box.height / 2);
  await expectAccountPage(reader.page, profile.handle);
});
