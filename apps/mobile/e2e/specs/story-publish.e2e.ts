// Publishing a text story from the own profile, and deleting it: the
// writer says what expiry cannot promise, one press sends one signed
// story, the viewer opens on it, another account sees it, and after the
// deletion nobody does.

import type { Page, Route } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  expectAccountPage,
  newProfile,
  openAccountPage,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, isHubRequest, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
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

const WORDS = "First light over the harbour.";

test("a person writes a text story, publishes it from the own profile, and deletes it after the question @desktop", async ({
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
  await page.getByRole("button", { name: text("ownProfile.newStory") }).click();

  // The writer, before this device published a story: the sentences about
  // expiry stand with the control that publishes.
  const writer = page.getByTestId("story-writer");
  await expect(writer.getByRole("heading", { name: text("storyWriter.title") })).toBeVisible();
  await expect(page).toHaveTitle(text("storyWriter.title"));
  for (const part of ["screenshot", "provider", "meaning"] as const) {
    await expect(writer.getByText(text(`storyWriter.expiry.${part}`))).toBeVisible();
  }
  await page.getByTestId("story-text").fill(WORDS);
  await expect(page.getByTestId("story-preview").getByText(WORDS, { exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page, "story writer");
  await shoot(page, "story writer");
  await walkScreen(page, "story writer");
  await axe(page, "story writer");

  // The hub's answer waits until the test lets it through.
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const hold = async (route: Route) => {
    if (route.request().method() !== "PUT") return route.fallback();
    await released;
    await route.continue();
  };
  const isStory = (url: URL) => isHubRequest(url) && url.pathname.startsWith("/stories/");
  await page.route(isStory, hold);
  const sent = recordHubRequests(page);
  await writer.getByRole("button", { name: text("storyWriter.publish") }).click();
  await expect(writer.getByRole("button", { name: text("storyWriter.publishing") })).toBeDisabled();
  release();

  // The viewer opens on the new story, in place of the writer.
  const story = page.getByTestId("story");
  await expect(story.getByText(WORDS, { exact: true })).toBeVisible();
  expect(new URL(page.url()).pathname).toBe(`/account-stories/${account}`);
  await expectAnnounced(page, "announcements", text("storyWriter.published"));
  expect(
    sent
      .filter(({ path }) => path.startsWith("/stories/") && !path.startsWith("/stories/by-account"))
      .map(({ method, signed }) => `${method} ${signed ? "signed" : "unsigned"}`),
  ).toEqual(["PUT signed"]);
  await page.unroute(isStory, hold);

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
  await expect(page.getByTestId("stories-none")).toBeVisible();
  await expect(page.getByTestId("stories-start")).toBeFocused();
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
