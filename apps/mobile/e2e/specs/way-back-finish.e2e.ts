// The last step of the way back by mail against a real hub that dates each
// request 14 days back: the browser takes the account, and the person makes a
// passkey for it as after a sign-up.

import { randomUUID } from "node:crypto";
import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, namedUrl, test } from "../fixtures";
import { appReady, expectProfileHeader, expectTabs, newProfile, openProfile } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { authenticator } from "../support/passkeys";
import { showScheme } from "../support/scheme";
import { accountWith, LAST_CODE, mailed, openWayBack, START_CODE } from "../support/wayBack";

const mails = join(tmpdir(), `ws-mails-${randomUUID()}`);
test.use({
  wayBack: true,
  hubEnv: { WS_TEST_HUB_MAILS: mails, WS_TEST_HUB_WAY_BACK_OPENS: "yes" },
});
test.afterAll(() => rmSync(mails, { force: true }));

test("the browser that waited takes the account with the code, and its person makes a new passkey", async ({
  page,
  stack,
  shoot,
}) => {
  test.slow();
  const inspect = async (name: string) => {
    const usual = page.viewportSize();
    await page.setViewportSize({ width: 195, height: 390 });
    await expectNoHorizontalOverflow(page, `${name}, narrow`);
    if (usual !== null) await page.setViewportSize(usual);
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    for (const scheme of ["light", "dark"] as const) {
      await showScheme(page, scheme);
      await expectAccessible(page, `${name} (${scheme})`);
    }
  };
  const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
  const code = page.getByTestId("way-back-code");
  const profile = newProfile();
  const address = `${profile.handle}@mail.example`;
  await accountWith(stack, mails, address, profile);

  // Passkeys refuse an address in numbers.
  await openWayBack(page, "wayBack.cannot", namedUrl(stack));
  await press(text("wayBack.none"));
  await page.getByTestId("way-back-address").fill(address);
  await press(text("wayBack.send"));
  await code.fill(await mailed(mails, address, START_CODE));
  await press(text("wayBack.next"));
  await press(text("wayBack.choose"));
  await press(text("wayBack.begin"));
  await expect(page.getByText(/You can take .* back now/)).toContainText(`@${profile.handle}`);
  await inspect("way back, ready");
  await press(text("wayBack.take"));
  await inspect("way back, before the last step");
  await press(text("wayBack.send"));
  await expect(code).toBeFocused();
  await code.fill(await mailed(mails, address, LAST_CODE));
  await inspect("way back, the last code");
  await press(text("takeBack.take"));
  await expect(page.getByRole("heading", { name: text("takeBack.back") })).toBeVisible();
  await inspect("way back, back");
  await press(text("wayBack.next"));

  // Every start leads there until the person has a way in of their own.
  const save = page.getByRole("button", { name: text("passkey.save.press") });
  await expect(save).toBeVisible();
  await page.reload();
  await appReady(page);
  await authenticator(page);
  await save.click();
  await expectTabs(page);
  await openProfile(page);
  await expectProfileHeader(page, profile);
});
