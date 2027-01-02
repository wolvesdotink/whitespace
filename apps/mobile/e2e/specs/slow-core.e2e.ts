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
  // The page asks for the core before it draws, so its `load` waits for it too.
  await page.goto("/", { waitUntil: "domcontentloaded" });
  const cover = page.getByTestId("session-loading");
  await expect(cover).toBeAttached();
  expect(core.requested()).toBe(true);
  // The 15 seconds start with the session, which starts as the cover is
  // drawn, once its first timers ran: within the first step of the clock.
  const STEP = 100;
  let elapsed = 0;
  const advance = async (ms: number) => {
    await page.clock.runFor(ms);
    elapsed += ms;
  };
  // The opening ends 850 ms after the page became interactive.
  const launch = page.locator("#launch");
  while ((await launch.count()) > 0) {
    expect(elapsed, "the launch screen stays").toBeLessThan(5_000);
    await advance(STEP);
  }
  await expect(cover).toBeVisible();
  await expect(cover).toHaveText(text("profile.body"));
  await shoot(page, "cover");

  // 14.8 seconds tells 15 from 14 apart.
  await advance(14_800 - elapsed);
  await expect(cover, "the cover lifted before 15 seconds").toBeVisible();
  await advance(15_000 + STEP - elapsed);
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
