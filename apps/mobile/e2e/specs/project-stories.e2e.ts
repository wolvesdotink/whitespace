// The stories in a project that is not public: two authors, whom the viewer
// names one by one, the owner, who takes the other's off the project, and a
// story written from the project's page.

import { randomBytes } from "node:crypto";
import type { Page } from "@playwright/test";
import { loadCrypto, systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import type { Stack } from "../harness/stack";
import { isolated, newProfile, openApp, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { answered } from "../support/collaboration";
import { ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

// It opens the projects too: without them no story names one.
test.use({ pages: true, hubEnv: { WS_TEST_HUB_PAID_WORK: "yes" } });

type Shoot = (page: Page, name: string) => Promise<void>;

const inspecting = (page: Page, shoot: Shoot) => async (name: string) => {
  await expectNoHorizontalOverflow(page, name);
  await shoot(page, name);
  await walkScreen(page, name);
  await expectAccessible(page, name);
};

/** A private project of the person on `page`, and another author who is in it with `role`. */
async function nightShift(page: Page, stack: Stack, role: "contributor" | "admin") {
  const crypto = await loadCrypto();
  const profile = await signedInAccount(page, newProfile("Ada Author"));
  const ada = await ownAuthor(page, crypto, stack);
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  const ben = await imageAuthor(crypto, hub, newProfile("Ben Supercalifragilisticexpialidocious"));
  const body = { name: "Night Shift", creation_key: randomBytes(16).toString("hex") };
  const { id } = await answered(ada.client.post("/projects", { body }));
  const { id: invitation_id } = await answered(
    ada.client.post("/projects/{id}/invitations", {
      path: { id },
      body: { account: ben.account, role },
    }),
  );
  await answered(
    ben.client.post("/projects/{id}/invitations/{invitation_id}/accept", {
      path: { id, invitation_id },
    }),
  );
  return { profile, ada, ben, id };
}

test("the owner of a project reads who wrote each story in it, and takes one off", async ({
  page,
  shoot,
  stack,
}) => {
  test.slow();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const inspect = inspecting(page, shoot);
  const { profile, ada, ben, id } = await nightShift(page, stack, "contributor");
  for (const [author, words] of [
    [ada, "The first night, from ten to six."],
    [ben, "Six in the morning. The paint is dry."],
  ] as const) {
    const story = author.session.signStory(words, { language: "en", createdAt: systemClock() });
    await answered(
      author.client.put("/stories/{story_id}", {
        path: { story_id: story.storyIdText },
        body: { ...story.body, project: id },
      }),
    );
  }

  // With reduced motion the viewer starts paused, so no story moves on.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openApp(page, `/project/${id}`);
  await page.getByRole("link", { name: text("stories.open"), exact: true }).click();
  await expect(page.getByRole("heading", { name: "Night Shift" })).toBeVisible();
  // Both can have the same second, and then their ids decide which comes first.
  const by = (name: string) =>
    text("stories.project.by", { name: isolated(name), project: isolated("Night Shift") });
  const author = page.getByTestId("story-author");
  await expect(author).toBeVisible();
  const startsWithAda = (await author.textContent()) === by(profile.name);
  const [first, second] = startsWithAda
    ? [profile.name, "Ben Supercalifragilisticexpialidocious"]
    : ["Ben Supercalifragilisticexpialidocious", profile.name];
  await expect(author).toHaveText(by(first));
  // Nobody but the members could open what a link leads to.
  await expect(page.getByRole("button", { name: /share/i })).toHaveCount(0);
  await button(text("stories.next")).click();
  await expect(author).toHaveText(by(second));
  await expectAnnounced(
    page,
    "announcements",
    text("stories.project.shown", { name: isolated(second), ago: text("stories.justNow") }),
  );
  if (startsWithAda) await expect(button(text("stories.previous"))).toBeEnabled();
  else await button(text("stories.previous")).click();
  await expect(author).toHaveText(by("Ben Supercalifragilisticexpialidocious"));
  await inspect("a member's story in a project");
  await page.setViewportSize({ width: 195, height: 422 });
  await inspect("a member's story in a project at 195 pixels");

  await button(text("stories.more")).click();
  await inspect("what else a member can do about a story");
  await button(text("stories.project.takeOff")).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspect("asked to take a story off a project");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("stories.project.takeOff"), exact: true })
    .click();
  await expectAnnounced(page, "announcements", text("stories.project.tookOff"));
  await expect(author).toHaveText(by(profile.name));
  // The own one is deleted, not taken off.
  await expect(button(text("stories.more"))).toHaveCount(0);

  const left = await answered(
    ben.client.get("/stories/by-project/{project}", { path: { project: id } }),
  );
  expect(left.stories.map(({ taken_off }) => taken_off ?? false).sort()).toEqual([false, true]);
});

test("a member sends a story into the project from its page, and reads that it was taken off", async ({
  page,
  shoot,
  stack,
}) => {
  test.slow();
  const { ben, id } = await nightShift(page, stack, "admin");
  const inspect = inspecting(page, shoot);
  const said = (what: "members" | "off") =>
    text(`storyWriter.project.${what}`, {
      ...{ project: isolated("Night Shift"), voice: "none", name: isolated("") },
    });
  // With reduced motion a story waits, so none ends while the test goes on.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openApp(page, `/project/${id}`);
  await page.getByRole("link", { name: text("storyWriter.title"), exact: true }).click();
  await expect(page.getByTestId("story-readers")).toHaveText(`${said("members")}${said("off")}`);
  await page.getByLabel(text("storyWriter.label")).fill("Six in the morning. The paint is dry.");
  await inspect("a story for the members of a project");
  await page.setViewportSize({ width: 195, height: 422 });
  await inspect("a story for the members of a project at 195 pixels");
  await page.getByRole("button", { name: text("storyWriter.publish"), exact: true }).click();
  await expect(page.getByTestId("story-author")).toBeVisible();

  const read = { path: { project: id } };
  const { stories } = await answered(ben.client.get("/stories/by-project/{project}", read));
  expect(stories).toHaveLength(1);
  const path = { story_id: stories[0]?.story_id ?? "", project: id };
  await answered(ben.client.delete("/stories/{story_id}/pages/{project}", { path }));
  await openApp(page, `/account-stories/${id}?of=project`);
  await expect(page.getByTestId("story-author")).toHaveText(
    text("stories.project.off", { project: isolated("Night Shift") }),
  );
  await inspect("an own story that was taken off a project");
});
