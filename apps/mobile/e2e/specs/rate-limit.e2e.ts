import { expect, test } from "../fixtures";
import { openEditProfile, openProfile, signedInAccount } from "../support/app";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

// One profile write per account every 10 minutes: onboarding spends it.
test.use({ hubEnv: { WS_API_RATE_LIMIT_PROFILE_WRITE: "account=1/600" } });

test("the hub's rate limit shows the sentence with the minutes to wait", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openEditProfile(page);
  await page.getByTestId("profile-name").fill("Robin Again");
  await page.getByRole("button", { name: text("editProfile.save") }).click();
  await expect(page.getByText(text("problem.rateLimitedIn", { minutes: 10 }))).toBeVisible();
  await shoot(page, "rate limited");
  await walkScreen(page, "edit profile, rate limited");
});
