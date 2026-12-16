import { expect, test } from "../fixtures";
import { expectWelcome } from "../support/app";
import { holdCore } from "../support/hub";
import { text } from "../support/messages";

// The app README: "If the client core has not arrived after 15 seconds, the
// cover gives way, and the load goes on." The profile tab then says that the
// app is still loading, and the app goes on by itself once the core arrives.
test("a client core that arrives after 15 seconds lifts the cover, says so, and goes on by itself", async ({
  page,
  stack,
  shoot,
}) => {
  await page.clock.install();
  const release = await holdCore(page, stack.coreChunk);
  await page.goto("/");
  const cover = page.getByTestId("session-loading");
  await expect(cover).toBeVisible();
  await expect(cover).toHaveText(text("profile.body"));
  await expect(page.locator("#launch")).toHaveCount(0);
  await shoot(page, "cover");

  await page.clock.runFor(14_000);
  await expect(cover, "the cover lifted before 15 seconds").toBeVisible();
  await page.clock.runFor(1_100);
  await expect(cover).toHaveCount(0);

  await page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile")}`) }).click();
  await expect(
    page.getByRole("heading", { name: text("unavailable.coreSlowTitle") }),
  ).toBeVisible();
  await expect(page.getByText(text("unavailable.coreSlowBody"))).toBeVisible();
  await expect(page.getByRole("button", { name: text("common.tryAgain") })).toBeVisible();
  await shoot(page, "still loading");

  release();
  await expectWelcome(page);
  await shoot(page, "welcome after the core arrived");
});
