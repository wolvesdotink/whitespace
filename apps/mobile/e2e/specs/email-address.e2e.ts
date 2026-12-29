// The email address of an account, against a real hub that writes its mails to
// a file: a person leaves out the question after the sign-up, adds an address
// from the account page with the code from the mail, another device hears of
// each change, and a new key for the account takes the address along.

import { randomUUID } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmWith,
  createAccount,
  expectTabs,
  isolated,
  keepWayIn,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  secondBrowser,
  shownPhrase,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

const mails = join(tmpdir(), `ws-mails-${randomUUID()}`);
const ADDRESS = "mira.north@mail.example";
const EMAIL = "/email-address";
test.use({ hubEnv: { WS_TEST_HUB_MAILS: mails } });

/** The code of the newest mail to `address`, once there are `count` of them. */
async function codeIn(address: string, count = 1): Promise<string> {
  let codes: string[] = [];
  await expect
    .poll(
      () => {
        const lines = existsSync(mails) ? readFileSync(mails, "utf8").split("\n") : [];
        const texts = lines.filter(Boolean).map((line) => JSON.parse(line));
        codes = texts
          .filter(({ to }) => to === address)
          .flatMap((mail) => /\b\d{8}\b/.exec(mail.text) ?? []);
        return codes.length;
      },
      { timeout: 20_000 },
    )
    .toBe(count);
  return codes.at(-1) ?? "";
}

test("a person adds an email address with the code from the mail, and a new key keeps it", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const check = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, newProfile());
  const way = await keepWayIn(page);
  await expect(page.getByText(text("email.stepTitle"))).toBeVisible();
  await check(page, "the question after the sign-up");
  await press(text("recovery.later"));
  await expectTabs(page);
  await openProfile(page);
  await openAccount(page);
  const panel = page.getByTestId("email-panel");
  await expect(panel.getByText(text("email.none"))).toBeVisible();
  await panel.getByRole("link", { name: text("email.add") }).click();
  await expect(page).toHaveURL(/\/email-address$/);
  await check(page, "no email address");

  await page.getByTestId("email-address").fill(ADDRESS);
  await press(text("email.add"));
  const add = text("email.do", { act: "add", by: "words" });
  await confirmWith(page, way, async () => {
    await check(page, "an email address before the yes");
    await press(add);
  });
  await expect(page.getByText(text("email.sent", { address: isolated(ADDRESS) }))).toBeVisible();
  const code = await codeIn(ADDRESS);
  await expect(page.locator(":focus")).toHaveAttribute("data-testid", "email-code");
  await page.getByTestId("email-code").fill(code === "00000000" ? "00000001" : "00000000");
  await press(text("email.confirm"));
  await expect(page.getByText(text("email.error.code_wrong"))).toBeVisible();
  await check(page, "a wrong code");
  // Neither the address nor what was signed for it is on the disk before it counts.
  expect(JSON.stringify(await stored(page))).not.toContain(ADDRESS);
  await page.getByTestId("email-code").fill(`${code.slice(0, 4)} ${code.slice(4)}`);
  await press(text("email.confirm"));
  await expect(page.getByTestId("email-now")).toContainText(ADDRESS);
  // The button that did it is gone, and the page takes the focus.
  await expect(page.locator(":focus")).toHaveText(text("email.title"));
  await check(page, "an email address");

  // As with the letters at double size.
  await page.setViewportSize({ width: 195, height: 700 });
  await check(page, "an email address at 195 pixels");
  await page.reload();
  await expect(page.getByTestId("email-now")).toContainText(ADDRESS);

  // The hub takes both, and the page says each time what the address does.
  await expect(page.getByText(text("email.wayBack"))).toBeVisible();
  const change = async (to: "on" | "off", means: string) => {
    const name = text("email.do", { act: to, by: "words" });
    await press(name);
    await confirmWith(page, way, async () => {
      await check(page, `before the way back goes ${to}`);
      await press(name);
    });
    await expect(page.getByText(means)).toBeVisible();
  };
  // A device that signs in now takes what it finds as known.
  const other = await secondBrowser(newContext, way);
  const known = () => other.evaluate(() => localStorage.getItem("whitespace.knownAddress"));
  await expect.poll(known).toContain('"use":"way-back"');
  const notice = other.getByTestId("account-notice");
  await expect(notice).toHaveCount(0);

  await change("off", text("email.notices"));
  await other.reload();
  const said = { address: isolated(ADDRESS), wayBack: "no" };
  await expect(notice).toContainText(text("email.news.off", said));
  await check(other, "the way back went off on another device");
  await other.setViewportSize({ width: 195, height: 700 });
  await check(other, "the same at 195 pixels");
  await notice.getByRole("button", { name: text("devices.dismiss") }).click();
  await expect(notice).toHaveCount(0);
  // Neither device names the mailbox to somebody who has the disk.
  for (const one of [page, other]) {
    expect(JSON.stringify(await stored(one))).not.toContain(ADDRESS);
  }
  await change("on", text("email.wayBack"));

  await openApp(page, "/new-recovery-words");
  await confirmWith(page, way, () => press(text("replace.next")));
  await expect(page.getByTestId("replace-address")).toHaveText(
    text("replace.address", { address: isolated(ADDRESS), wayBack: "yes" }),
  );
  await check(page, "what stays with a new key");
  await press(text("replace.next"));
  await press(text("recovery.show"));
  const fresh = await shownPhrase(page);
  await press(text("recovery.written"));
  await page.getByTestId("phrase").fill(fresh);
  await press(text("replace.finish"));
  await expect(page.getByText(text("replace.replacedHelp"))).toBeVisible();
  await press(text("replace.done"));
  // The way back is under way after the press, and would end the next one.
  await expect(page).not.toHaveURL(/new-recovery-words/);
  await openApp(page, EMAIL);
  await expect(page.getByTestId("email-now")).toContainText(ADDRESS);
  await expect(page.getByText(text("email.unconfirmed"))).toHaveCount(0);
});
