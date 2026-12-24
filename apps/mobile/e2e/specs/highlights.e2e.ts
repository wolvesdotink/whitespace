// Keeping a story on the profile: the author keeps a photo story from the
// viewer, its photo is not sent a second time, another account finds it in
// the row of the page and reads why it is there, and the author takes it off.

import { scene } from "@whitespace/crypto/test-png";
import { decodePng, encodeJpeg } from "../../src/testing/nodePhotos";
import { expect, test } from "../fixtures";
import {
  newProfile,
  openAccountPage,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

// The hosted provider that takes the photo's upload needs the hub at an
// origin of its own, as in the composer's photo spec.
test.use({ hubOrigin: "other" });

const HILLS = "Hills under a pale sun, seen from the valley.";
const OVER = "Up here since six this morning.";

test("a person keeps a photo story on their profile, somebody else finds it there, and the person takes it off @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const reader = await secondAccount(newContext, newProfile("Rita Reader"));
  const profile = await signedInAccount(page, newProfile("Pat Painter"));
  const check = async (screen: string, of = page) => {
    await expectNoHorizontalOverflow(of, screen);
    await shoot(of, screen);
    await walkScreen(of, screen);
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(of, scheme);
      await expectAccessible(of, `${screen} (${scheme})`);
    }
    await showScheme(of, null);
  };
  // The viewer then starts paused, and closes on no slow machine.
  await page.emulateMedia({ reducedMotion: "reduce" });
  const uploads: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/v1/uploads")) {
      uploads.push(request.url());
    }
  });
  await openProfile(page);
  await page.getByRole("button", { name: text("ownProfile.newStory") }).click();
  const pixels = decodePng(scene(640, 480, 0));
  if (pixels === null) throw new Error("the scene did not decode");
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: text("storyWriter.addPhoto") }).click();
  const buffer = Buffer.from(encodeJpeg(pixels));
  await (await chooser).setFiles([{ name: "hills.jpg", mimeType: "image/jpeg", buffer }]);
  await page.getByTestId("story-photo").fill(HILLS);
  await page.getByTestId("story-words").fill(OVER);
  await page.getByRole("button", { name: text("storyWriter.publish") }).click();
  await expectDrawn(page, "story", HILLS);
  expect(uploads).toHaveLength(1);

  const keep = page.getByRole("button", { name: text("highlights.keep") });
  await keep.click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await check("keeping a story");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("highlights.keep") })
    .click();
  await expect(page.getByTestId("is-highlight")).toHaveText(text("highlights.is"));
  await expectAnnounced(page, "announcements", text("highlights.kept"));
  await expect(keep).toHaveCount(0);
  expect(uploads).toHaveLength(1);

  // The hub says so again after a reload, and the story can go without it.
  await page.reload();
  await expect(page.getByTestId("is-highlight")).toBeVisible();
  await page.getByRole("button", { name: text("stories.delete") }).click();
  await expect(page.getByTestId("confirm-question")).toContainText(
    text("highlights.staysAfterStory"),
  );
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("stories.delete") })
    .click();
  await expect(page.getByTestId("story-deleted")).toBeVisible();

  await openAccountPage(reader.page, profile.handle);
  const tile = reader.page.getByTestId("highlights").getByRole("link");
  await expect(tile).toHaveCount(1);
  await expect(tile).toHaveAccessibleName(new RegExp(HILLS));
  await check("a page with a highlight", reader.page);
  await tile.click();
  await expect(reader.page.getByTestId("highlight-notice")).toHaveText(text("highlights.page"));
  await expect(reader.page.getByTestId("highlight-notice")).toBeInViewport();
  await expect(reader.page.getByText(OVER, { exact: true })).toBeVisible();
  await check("the page of a highlight", reader.page);

  await page.getByTestId("highlights").getByRole("link").click();
  await page.getByRole("button", { name: text("highlights.menu") }).click();
  await page.getByRole("button", { name: text("highlights.takeOff") }).click();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("highlights.takeOff") })
    .click();
  await expectAnnounced(page, "announcements", text("highlights.takenOff"));
  await expect(page.getByTestId("highlights")).toHaveCount(0);
  await openAccountPage(reader.page, profile.handle);
  await expect(reader.page.getByTestId("highlights")).toHaveCount(0);
});
