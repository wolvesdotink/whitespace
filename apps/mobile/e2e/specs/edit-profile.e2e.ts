import { expect, test } from "../fixtures";
import {
  expectProfileHeader,
  openEditProfile,
  openProfile,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { text } from "../support/messages";

test("editing the profile shows the hub's refusal of a taken handle at the field, then saves @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const other = await secondAccount(newContext);
  const own = await signedInAccount(page);
  await openProfile(page);
  await openEditProfile(page);
  await expect(page.getByRole("heading", { name: text("editProfile.title") })).toBeVisible();
  await expect(page.getByTestId("profile-handle")).toHaveValue(own.handle);
  await expect(page.getByTestId("profile-name")).toHaveValue(own.name);
  await shoot(page, "edit");

  const handle = page.getByTestId("profile-handle");
  await handle.fill(other.profile.handle);
  await page.getByRole("button", { name: text("editProfile.save") }).click();
  const refusal = page
    .getByRole("alert")
    .filter({ hasText: text("profileForm.error.handleTaken") });
  await expect(refusal).toBeVisible();
  await expect(handle).toHaveAttribute("aria-invalid", "true");
  // The error is the field's description, so a screen reader hears it there.
  const describedBy = (await handle.getAttribute("aria-describedby")) ?? "";
  const ids = describedBy.split(" ");
  const errorId = await refusal.getAttribute("id");
  expect(ids).toContain(errorId);
  await shoot(page, "edit handle taken");

  const edited = { handle: own.handle, name: "Robin Edited" };
  await handle.fill(own.handle);
  await page.getByTestId("profile-name").fill(edited.name);
  const bio = "Photos of bridges and the rivers under them.";
  await page.getByTestId("profile-bio").fill(bio);
  await page.getByRole("button", { name: text("editProfile.save") }).click();
  await expect(page.getByTestId("profile-header")).toBeVisible();
  await expectProfileHeader(page, edited);
  await expect(page.getByTestId("profile-header").getByText(bio)).toBeVisible();
  await shoot(page, "profile edited");

  await page.reload();
  await openProfile(page);
  await expectProfileHeader(page, edited);
  await expect(page.getByTestId("profile-header").getByText(bio)).toBeVisible();
});
