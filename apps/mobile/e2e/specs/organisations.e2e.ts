// The path two people take through an organisation, against the real hub:
// one creates it and invites the other, who accepts; a role changes, a
// member is removed and invited again, and the first owner leaves once
// there is a second, who renames and deletes it. The last owner is told why
// they cannot leave.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

const NAME = "Studio North";
const named = { name: isolated(NAME) };

/** Presses `label`, answers the question that takes focus with `answer`. */
async function confirm(page: Page, label: string, answer = label): Promise<void> {
  await page.getByRole("button", { name: label, exact: true }).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await page.getByTestId("confirm").getByRole("button", { name: answer, exact: true }).click();
}

test("a person creates an organisation, invites another, changes their role, removes them, and leaves once there is a second owner @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const vera = await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  /** Looks at a screen: in light and dark, with the keyboard, and with axe. */
  const inspect = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };

  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("organisations.link"), exact: true }).click();
  await expect(page.getByTestId("organisations-empty")).toBeVisible();
  await inspect(page, "no organisation");

  // The hub refuses an empty name; the sentence shows at the field.
  await page.getByRole("link", { name: text("newOrganisation.title"), exact: true }).click();
  const create = page.getByRole("button", { name: text("newOrganisation.create"), exact: true });
  await create.click();
  await expect(page.getByTestId("organisation-name")).toBeFocused();
  await expect(page.getByText(text("profileForm.error.nameEmpty"))).toBeVisible();
  await inspect(page, "new organisation");
  await page.getByTestId("organisation-name").fill(NAME);
  await page.getByTestId("organisation-description").fill("Sound and light for small stages.");
  await create.click();
  await expect(page.getByRole("heading", { name: NAME, exact: true })).toBeVisible();
  const address = new URL(page.url()).pathname;

  // The only owner cannot leave, and reads why.
  const leave = text("organisation.leave");
  await confirm(page, leave);
  await expect(page.getByTestId("change-failed")).toHaveText(text("organisations.error.lastOwner"));
  await expect(page.getByTestId("change-failed")).toBeFocused();

  const invite = async (role: "member" | "owner") => {
    await page.getByRole("button", { name: text("organisation.invite"), exact: true }).click();
    await expect(page.getByTestId("invite-handle")).toBeFocused();
    await page.getByTestId("invite-handle").fill(`@${ada.profile.handle}`);
    await page
      .getByTestId("invite-role")
      .getByRole("button", { name: text(`organisations.role.${role}`), exact: true })
      .click();
    if (role === "member") await inspect(page, "invite form");
    await page
      .getByRole("button", { name: text("organisation.sendInvitation"), exact: true })
      .click();
    await expect(page.getByTestId("sent-invitation").getByText("Ada Author")).toBeVisible();
  };
  const accept = async () => {
    await openApp(ada.page, "/your-organisations");
    const invitation = ada.page.getByTestId("invitation");
    await expect(invitation.getByText("Vera Viewer")).toBeVisible();
    await invitation
      .getByRole("button", { name: text("organisations.acceptName", named), exact: true })
      .click();
    await expect(invitation).toHaveCount(0);
    await expect(ada.page.getByTestId("organisations-start")).toBeFocused();
    await expectAnnounced(ada.page, "announcements", text("organisations.joined", named));
  };
  const member = page.getByTestId("member").filter({ hasText: "Ada Author" });
  const adaNamed = { name: isolated("Ada Author") };
  const menu = text("organisation.memberMenu", adaNamed);

  await invite("member");
  await openApp(ada.page, "/your-organisations");
  await expect(ada.page.getByTestId("invitation")).toBeVisible();
  await inspect(ada.page, "received invitation");
  await accept();
  await openApp(ada.page, address);
  await expect(ada.page.getByTestId("member")).toHaveCount(2);
  await expect(
    ada.page.getByRole("button", { name: text("organisation.invite"), exact: true }),
  ).toHaveCount(0);
  await inspect(ada.page, "organisation as a member");

  // The owner reads the page again, and changes the role.
  await openApp(page, address);
  await member.getByRole("button", { name: menu, exact: true }).click();
  await inspect(page, "organisation as its owner");
  await confirm(page, text("organisations.role.editor"), text("organisation.changeRole"));
  const role = text("organisation.role", { role: text("organisations.role.editor") });
  await expect(member.getByText(role, { exact: true })).toBeVisible();
  await expect(member.getByRole("button", { name: menu, exact: true })).toBeFocused();

  // The hub holds the role: it shows when the page is read again.
  await openApp(page, address);
  await expect(member.getByText(role, { exact: true })).toBeVisible();

  // Removing asks too, and what the removed member had open is gone.
  await member.getByRole("button", { name: menu, exact: true }).click();
  await page.getByRole("button", { name: text("organisation.remove"), exact: true }).click();
  await inspect(page, "remove question");
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("organisation.remove"), exact: true })
    .click();
  await expect(member).toHaveCount(0);
  await expectAnnounced(page, "announcements", text("organisation.removed", adaNamed));
  await openApp(ada.page, address);
  await expect(ada.page.getByTestId("organisation-ended")).toHaveText(
    text("organisations.error.gone"),
  );

  // With a second owner, the first can leave.
  await invite("owner");
  await accept();
  await confirm(page, leave);
  await expect(page.getByTestId("organisation-ended")).toHaveText(text("organisation.left", named));
  await expect(page.getByTestId("organisation-ended")).toBeFocused();
  await inspect(page, "organisation left");
  await openApp(ada.page, address);
  await expect(ada.page.getByTestId("member")).toHaveCount(1);
  await expect(ada.page.getByText(`@${vera.handle}`)).toHaveCount(0);

  // The owner who is left corrects the name, then deletes the organisation.
  const button = (label: string) => ada.page.getByRole("button", { name: label, exact: true });
  await button(text("organisation.changeWords")).click();
  await expect(ada.page.getByTestId("words-warning")).toBeFocused();
  await inspect(ada.page, "name and description form");
  await ada.page.getByTestId("organisation-name").fill("Studio South");
  await button(text("organisation.saveWords")).click();
  await expect(button(text("organisation.changeWords"))).toBeFocused();
  await button(text("organisation.delete")).click();
  await expect(ada.page.getByTestId("confirm-question")).toBeFocused();
  await ada.page.getByTestId("type-name").fill("Studio South");
  await inspect(ada.page, "delete question");
  await ada.page.getByTestId("confirm").getByRole("button").last().click();
  const deleted = text("organisation.deleted", { name: isolated("Studio South") });
  await expect(ada.page.getByTestId("organisation-ended")).toHaveText(deleted);
});
