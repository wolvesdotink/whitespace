// The own stories that a browser keeps after they end, in its real storage.

import { expect, test } from "../fixtures";
import {
  openAccount,
  openApp,
  openProfile,
  openStoryWriter,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const WORDS = "First light over the harbour.";

test("a person has this browser keep their stories, finds one after a reload, and deletes all of them", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("keptStories.title") }).click();
  const now = page.getByTestId("keeping-now");
  await expect(now).toHaveText(text("keptStories.nowOff"));
  await expect(page.getByText(text("keptStories.browser"))).toBeVisible();
  await page.getByRole("button", { name: text("keptStories.on") }).click();
  await expect(now).toHaveText(text("keptStories.nowOn"));

  // With reduced motion a story waits, so none ends while the test goes on.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openApp(page);
  await openProfile(page);
  await openStoryWriter(page);
  await page.getByTestId("story-text").fill(WORDS);
  await page.getByRole("button", { name: text("storyWriter.publish") }).click();
  await expect(page.getByTestId("story").getByText(WORDS, { exact: true })).toBeVisible();

  await openApp(page, "/kept-stories");
  const copy = page.getByTestId("kept-story");
  await expect(copy.getByText(WORDS, { exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page, "kept stories");
  await walkScreen(page, "kept stories");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `kept stories (${scheme})`);
  }
  await showScheme(page, null);
  await shoot(page, "kept stories");

  await page.getByRole("button", { name: text("keptStories.deleteAll") }).click();
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("keptStories.deleteAll") })
    .click();
  await expect(copy).toHaveCount(0);
  await openApp(page, "/kept-stories");
  await expect(page.getByTestId("kept-none")).toBeVisible();
  await expect(now).toHaveText(text("keptStories.nowOn"));
});
