// How two people come to post as one organisation: an owner sets it up, and
// lets an editor's device in once the codes on both screens are the same. The
// key goes from one app to the other through the real hub. Then the owner
// renews it, and again after the editor left. And what both see when they
// write one shared draft at once.

import type { Locator, Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { isolated, newProfile, openApp, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ pages: true, hubEnv: { WS_TEST_HUB_VOICES: "yes" } });

const from = isolated("Studio North");
const ada = isolated("Ada Author");
const button = (page: Page | Locator, name: string) =>
  page.getByRole("button", { name, exact: true });

type Shoot = (page: Page, name: string) => Promise<unknown>;

const inspecting = (shoot: Shoot) => async (on: Page, name: string) => {
  const usual = on.viewportSize();
  await on.setViewportSize({ width: 195, height: 390 });
  await expectNoHorizontalOverflow(on, `${name}, narrow`);
  await shoot(on, `${name}, narrow`);
  if (usual !== null) await on.setViewportSize(usual);
  await expectNoHorizontalOverflow(on, name);
  await shoot(on, name);
  await walkScreen(on, name);
  await expectAccessible(on, name);
};

/** An organisation of the account on `page`, with an editor who accepted. */
async function withEditor(page: Page, newContext: Parameters<typeof secondAccount>[0]) {
  await signedInAccount(page, newProfile("Vera Viewer"));
  const editor = await secondAccount(newContext, newProfile("Ada Author"));

  await openApp(page, "/new-organisation");
  await page.getByTestId("organisation-name").fill("Studio North");
  await button(page, text("newOrganisation.create")).click();
  await expect(page.getByTestId("member")).toBeVisible();
  const address = new URL(page.url()).pathname;
  await button(page, text("organisation.invite")).click();
  await page.getByTestId("invite-handle").fill(`@${editor.profile.handle}`);
  await page
    .getByTestId("invite-role")
    .getByRole("button", { name: text("organisations.role.editor"), exact: true })
    .click();
  await button(page, text("organisation.sendInvitation")).click();
  await expect(page.getByTestId("sent-invitation")).toBeVisible();
  await openApp(editor.page, "/your-organisations");
  await button(editor.page, text("organisations.acceptName", { name: from })).click();
  await expect(editor.page.getByTestId("invitation")).toHaveCount(0);

  return { editor, address };
}

test("an owner lets an editor in after both compared the code, and renews the right to post", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = inspecting(shoot);
  const { editor, address } = await withEditor(page, newContext);
  await openApp(editor.page, address);
  const theirs = editor.page.getByTestId("voice");
  await expect(theirs).toContainText(text("voice.none", { name: from }));
  const own = page.getByTestId("voice");
  await expect(own).toContainText(text("voice.offer", { name: from }));
  await inspect(page, "nobody can post yet");
  await button(page, text("voice.setUp")).click();
  await expect(own).toContainText(text("voice.can", { name: from }));
  await expectAnnounced(page, "announcements", text("voice.isSetUp"));

  // The editor's app names its device to the hub by itself, and waits.
  await openApp(editor.page, address);
  await expect(theirs).toContainText(text("voice.waits", { name: from }));
  await inspect(editor.page, "waits to be let in");
  await editor.page.getByRole("link", { name: text("voice.seeCode"), exact: true }).click();
  const digits = editor.page.getByTestId("own-code-digits");
  await expect(digits).toHaveText(/^(\d{5} ){5}\d{5}$/);
  await inspect(editor.page, "own code");
  const code = (await digits.textContent()) ?? "";

  await openApp(page, address);
  await button(page, text("voice.letIn", { name: ada, from })).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await expect(page.getByTestId("confirm-question")).toHaveText(
    text("voice.letInConfirm", { name: ada, from, code }),
  );
  await inspect(page, "compare the code");
  await button(page, text("voice.sameCode")).click();
  await expectAnnounced(page, "announcements", text("voice.isIn", { name: ada, from }));
  await expect(button(page, text("voice.letIn", { name: ada, from }))).toHaveCount(0);

  await openApp(editor.page, address);
  await expect(theirs).toContainText(text("voice.can", { name: from }));
  await inspect(editor.page, "can post");

  await page.getByRole("link", { name: text("voice.seeDevices"), exact: true }).click();
  await expect(page.getByTestId("voice-device")).toHaveCount(2);
  await inspect(page, "devices that can post");
  const renew = async () => {
    await button(page, text("voice.renew")).click();
    await expect(page.getByTestId("confirm-question")).toBeFocused();
    await button(page.getByTestId("confirm"), text("voice.renew")).click();
    await expectAnnounced(page, "announcements", text("voice.renewed"));
    await expect(page.getByTestId("confirm")).toHaveCount(0);
  };
  await renew();
  // The editor's app gets the new one by itself.
  await openApp(editor.page, address);
  await expect(theirs).toContainText(text("voice.can", { name: from }));

  await button(editor.page, text("organisation.leave")).click();
  await button(editor.page.getByTestId("confirm"), text("organisation.leave")).click();
  await expect(theirs).toHaveCount(0);
  await openApp(page, address);
  const due = text("voice.due", { from, date: "DATE" }).split("DATE")[0] ?? "";
  await expect(own).toContainText(due);
  await inspect(page, "somebody is gone");
  await renew();
  await expect(own).not.toContainText(due);
  await expect(own).toContainText(text("voice.can", { name: from }));
});

test("an owner and an editor write one shared draft at once, and neither loses words", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = inspecting(shoot);
  const { editor, address } = await withEditor(page, newContext);
  const words = (on: Page) => on.getByTestId("compose-text");
  const save = (on: Page) => button(on, text("sharedDrafts.save")).click();
  const follow = (on: Page, name: string) => on.getByRole("link", { name, exact: true }).click();

  await openApp(page, address);
  await follow(page, text("sharedDrafts.open"));
  await follow(page, text("sharedDrafts.new"));
  await words(page).fill("We open on Friday.");
  await inspect(page, "a new shared draft");
  await save(page);
  await expect(page.getByTestId("shared-draft-page")).toContainText("We open on Friday.");
  await inspect(page, "a shared draft");

  await openApp(editor.page, address.replace("/organisation/", "/organisation-drafts/"));
  await expect(editor.page.getByTestId("shared-draft")).toHaveCount(1);
  await inspect(editor.page, "the shared drafts");
  await follow(
    editor.page,
    text("sharedDrafts.readNamed", { text: isolated("We open on Friday.") }),
  );
  await follow(editor.page, text("sharedDrafts.edit"));
  await expect(words(editor.page)).toHaveValue("We open on Friday.");
  await words(editor.page).fill("We open on Friday at six.");

  await follow(page, text("sharedDrafts.edit"));
  await expect(words(page)).toHaveValue("We open on Friday.");
  await words(page).fill("We open on Saturday.");
  await save(page);
  await expect(page.getByTestId("shared-draft-page")).toContainText("Saturday");

  await save(editor.page);
  const theirs = editor.page.getByTestId("draft-theirs");
  await expect(theirs).toContainText("We open on Saturday.");
  await expect(words(editor.page)).toHaveValue("We open on Friday at six.");
  await inspect(editor.page, "two versions of a shared draft");
  await button(theirs, text("sharedDrafts.takeTheirs")).click();
  await expect(words(editor.page)).toHaveValue("We open on Saturday.");
  await expect(editor.page.getByTestId("draft-left")).toContainText("We open on Friday at six.");
  await inspect(editor.page, "the text that did not stay");

  await button(page, text("sharedDrafts.delete")).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await button(page.getByTestId("confirm"), text("sharedDrafts.delete")).click();
  await expect(page.getByTestId("shared-drafts")).toContainText(text("sharedDrafts.none"));
  await expectAnnounced(page, "announcements", text("sharedDrafts.deleted"));
});
