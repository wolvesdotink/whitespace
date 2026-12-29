// The way back by mail against a real hub, up to the wait: a browser that
// knows nothing asks for an account, and the link in the mail stops it.

import { randomUUID } from "node:crypto";
import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { newProfile, openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";
import { accountWith, mailed, openWayBack, START_CODE } from "../support/wayBack";

const mails = join(tmpdir(), `ws-mails-${randomUUID()}`);
test.use({ wayBack: true, hubEnv: { WS_TEST_HUB_MAILS: mails } });
test.afterAll(() => rmSync(mails, { force: true }));

test("somebody who can sign in with nothing asks for the account, and the link in the mail stops it", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  test.slow();
  const inspect = async (on: Page, name: string) => {
    const usual = on.viewportSize();
    await on.setViewportSize({ width: 195, height: 390 });
    await expectNoHorizontalOverflow(on, `${name}, narrow`);
    if (usual !== null) await on.setViewportSize(usual);
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(on, scheme);
      await expectAccessible(on, `${name} (${scheme})`);
    }
  };
  const press = (name: string, on = page) => on.getByRole("button", { name, exact: true }).click();
  const profile = newProfile();
  const address = `${profile.handle}@mail.example`;
  await accountWith(stack, mails, address, profile);

  await openWayBack(page, "wayBack.cannot");
  await expect(page).toHaveTitle(text("wayBack.title"));
  await inspect(page, "way back, other ways first");
  await press(text("wayBack.none"));
  await page.getByTestId("way-back-address").fill(address);
  await press(text("wayBack.send"));
  const code = await mailed(mails, address, START_CODE);
  await expect(page.getByTestId("way-back-code")).toBeFocused();
  await page.getByTestId("way-back-code").fill(`${code.slice(0, 4)} ${code.slice(4)}`);
  await inspect(page, "way back, the code");
  await press(text("wayBack.next"));
  await expect(page.getByText(`@${profile.handle}`)).toBeVisible();
  await inspect(page, "way back, whose account");
  await press(text("wayBack.choose"));
  await inspect(page, "way back, before");
  await press(text("wayBack.begin"));
  const waits = page.getByText(/You can go on from .* on this device only/);
  await expect(waits).toContainText(`@${profile.handle}`);
  await expect(page.locator(":focus")).toHaveText(text("wayBack.title"));
  await inspect(page, "way back, the wait");

  // The browser keeps it, and nothing of what the person typed.
  await openWayBack(page, "wayBack.show");
  await expect(waits).toBeVisible();

  // The owner asks too, reads that somebody was first, and gets the link again.
  const other = await (await newContext()).newPage();
  await openWayBack(other, "wayBack.cannot");
  await press(text("wayBack.none"), other);
  await other.getByTestId("way-back-address").fill(address);
  await press(text("wayBack.send"), other);
  await other.getByTestId("way-back-code").fill(await mailed(mails, address, START_CODE, code));
  await press(text("wayBack.next"), other);
  await inspect(other, "way back, somebody was first");
  const token = await mailed(mails, address, /(?<=\/stop#)\S+/);
  await press(text("wayBack.link"), other);
  await expect(other.getByText(text("wayBack.linkSent"))).toBeVisible();
  await openApp(other, `/stop#${token}`);
  await other.getByRole("button", { name: text("stop.press") }).click();
  await expect(other.getByText(text("stop.stopped"))).toBeVisible();

  await openWayBack(page, "wayBack.show");
  await expect(page.getByText(/No request for .* is running from this device/)).toBeVisible();
  await press(text("wayBack.forget"));
  await expect(page.getByRole("button", { name: text("wayBack.none") })).toBeVisible();
});
