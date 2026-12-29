import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectWelcome,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  signOut,
} from "../support/app";

test("two tabs of one browser follow each other without a reload", async ({ context, shoot }) => {
  const first = await context.newPage();
  const second = await context.newPage();
  await openApp(first);
  await openApp(second);
  await expectWelcome(first);
  await expectWelcome(second);

  await createAccount(first);
  // The second tab learns of the account over the channel and leaves the
  // welcome screen for the same step.
  await expect(second.getByTestId("welcome")).toHaveCount(0);
  await expect(second.getByTestId("profile-handle")).toBeVisible();
  await shoot(second, "second tab after creation");

  await chooseProfile(first, newProfile());
  await confirmRecovery(first);
  await openProfile(first);
  await openAccount(first);
  await signOut(first);
  await expect(second.getByTestId("welcome-ended")).toBeVisible();
  await shoot(second, "second tab after sign-out");
});
