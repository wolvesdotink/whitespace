// The path two people take through a project, against the real hub: one
// creates it, corrects its name and invites the other, who accepts; the owner
// is told why they cannot leave, hands the project over, and leaves; the new
// owner archives it.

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

const NAME = "Night Shift";
const named = { name: isolated(NAME) };

test("a person creates a project, invites another, hands it over and leaves, and the new owner archives it @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  await signedInAccount(page, newProfile("Vera Viewer"));
  const ada = await secondAccount(newContext, newProfile("Ada Author"));
  /** Looks at a screen: in light and dark, with the keyboard, and with axe. */
  const inspect = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const press = (on: Page, name: string) => on.getByRole("button", { name, exact: true }).click();
  const answer = (on: Page, name: string) =>
    on.getByTestId("confirm").getByRole("button", { name, exact: true }).click();

  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("projects.link"), exact: true }).click();
  await expect(page.getByTestId("projects-empty")).toBeVisible();
  await page.getByRole("link", { name: text("newProject.title"), exact: true }).click();
  await page.getByTestId("project-name").fill("Nigth Shift");
  await page.getByTestId("project-description").fill("A film shot between dusk and dawn.");
  await press(page, text("newProject.create"));
  await press(page, text("organisation.changeWords"));
  await expect(page.getByTestId("words-warning")).toBeFocused();
  await inspect(page, "name and description form");
  await page.getByTestId("project-name").fill(NAME);
  await page.getByTestId("project-links").fill("Example.org\nhttps://example.org/dusk");
  await press(page, text("organisation.saveWords"));
  await expect(page.getByRole("heading", { name: NAME, exact: true })).toBeVisible();
  await expect(page.getByTestId("page-links").getByRole("link")).toHaveText([
    "example.org",
    "example.org/dusk",
  ]);
  const address = new URL(page.url()).pathname;

  await press(page, text("organisation.invite"));
  await page.getByTestId("invite-handle").fill(`@${ada.profile.handle}`);
  await press(page, text("organisation.sendInvitation"));
  await expect(page.getByTestId("sent-invitation").getByText("Ada Author")).toBeVisible();

  await openApp(ada.page, "/your-projects");
  await press(ada.page, text("organisations.acceptName", named));
  await expect(ada.page.getByTestId("projects-start")).toBeFocused();
  await expectAnnounced(ada.page, "announcements", text("organisations.joined", named));
  await inspect(ada.page, "projects");

  // The owner cannot leave yet, and the answer leads to the members.
  await openApp(page, address);
  await press(page, text("project.leave"));
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspect(page, "owner asks to leave");
  await answer(page, text("project.toMembers"));
  await expect(
    page.locator(":focus").getByRole("heading", { name: text("organisation.members") }),
  ).toBeVisible();

  const adaNamed = { name: isolated("Ada Author") };
  await press(page, text("organisation.memberMenu", adaNamed));
  await press(page, text("projects.role.owner"));
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  await inspect(page, "hand over question");
  await answer(page, text("project.handOver"));
  await expectAnnounced(page, "announcements", text("project.handedOver", adaNamed));

  // The hub holds it: the former owner is an admin, and may leave.
  await openApp(page, address);
  await expect(page.getByRole("button", { name: text("project.archive") })).toHaveCount(0);
  await press(page, text("project.leave"));
  await answer(page, text("project.leave"));
  await expect(page.getByTestId("project-ended")).toBeFocused();

  await openApp(ada.page, address);
  await expect(ada.page.getByTestId("member")).toHaveCount(1);
  await press(ada.page, text("project.archive"));
  await inspect(ada.page, "archive question");
  await answer(ada.page, text("project.archive"));
  await expect(ada.page.getByTestId("project-note")).toHaveText(text("project.archived"));
  await expect(ada.page.getByTestId("project-note")).toBeFocused();
  await openApp(ada.page, address);
  await expect(ada.page.getByTestId("project-note")).toHaveText(text("project.archived"));
  await inspect(ada.page, "archived project");
});
