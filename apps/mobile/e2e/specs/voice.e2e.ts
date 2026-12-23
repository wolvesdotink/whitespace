// How two people come to post as one organisation: an owner sets it up, and
// lets an editor's device in once the codes on both screens are the same. The
// key goes from one app to the other through the real hub. Then the owner
// renews it, and again after the editor left.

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

test("an owner lets an editor in after both compared the code, and renews the right to post @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const inspect = async (on: Page, name: string) => {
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
