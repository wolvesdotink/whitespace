import { expect, test } from "../fixtures";
import { expectWelcome, openComposer, openProfile, signedInAccount } from "../support/app";
import { holdCore } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

// The app README: "If the client core has not arrived after 15 seconds, the
// cover gives way, and the load goes on." The profile tab then says that the
// app is still loading, and the app goes on by itself once the core arrives.
test("a client core that arrives after 15 seconds lifts the cover, says so, and goes on by itself", async ({
  page,
  stack,
  shoot,
}) => {
  // The clock stands still from the first script on and moves only by
  // `runFor`, however long the steps between take in real time.
  const start = new Date("2026-01-01T00:00:00Z");
  await page.clock.install({ time: start });
  await page.clock.pauseAt(start);
  const core = await holdCore(page, stack.coreChunk);
  await page.goto("/");
  // The 15 seconds start when the page asks for the core, which it does
  // once its first timers ran. The clock moves in steps of `STEP` until
  // then, so that moment lies within the last step.
  const STEP = 100;
  let elapsed = 0;
  const advance = async (ms: number) => {
    await page.clock.runFor(ms);
    elapsed += ms;
  };
  while (!core.requested()) {
    expect(elapsed, "the page did not ask for the core").toBeLessThan(5_000);
    await advance(STEP);
  }
  const asked = elapsed;
  // The opening ends 850 ms after the page became interactive.
  const launch = page.locator("#launch");
  while ((await launch.count()) > 0) {
    expect(elapsed - asked, "the launch screen stays").toBeLessThan(5_000);
    await advance(STEP);
  }
  const cover = page.getByTestId("session-loading");
  await expect(cover).toBeVisible();
  await expect(cover).toHaveText(text("profile.body"));
  await shoot(page, "cover");

  // The page asked after `asked - STEP`, so the cover may lift no earlier
  // than `asked - STEP + 15 s`: 14.8 seconds tells 15 from 14 apart.
  await advance(asked + 14_800 - elapsed);
  await expect(cover, "the cover lifted before 15 seconds").toBeVisible();
  await advance(asked + 15_000 - elapsed);
  await expect(cover).toHaveCount(0);
  // What follows does not depend on the time.
  await page.clock.resume();

  await page.getByRole("tab", { name: new RegExp(`^${text("tabs.profile")}`) }).click();
  // Home lies under the open tab and says the same.
  const profile = page.locator("#tabpanel-profile");
  await expect(
    profile.getByRole("heading", { name: text("unavailable.coreSlowTitle") }),
  ).toBeVisible();
  await expect(profile.getByText(text("unavailable.coreSlowBody"))).toBeVisible();
  await expect(profile.getByRole("button", { name: text("common.tryAgain") })).toBeVisible();
  await shoot(page, "still loading");
  await walkScreen(page, "still loading");

  core.release();
  await expectWelcome(page);
  await shoot(page, "welcome after the core arrived");
});

// React keeps an empty page on screen for 300 ms once a screen waits for a script.
test("a screen that opens for the first time waits for no script", async ({ page }) => {
  await signedInAccount(page);
  const scripts: string[] = [];
  page.on("request", (request) => {
    if (request.resourceType() === "script") scripts.push(request.url());
  });
  await openComposer(page);
  await openProfile(page);
  expect(scripts).toEqual([]);
});
