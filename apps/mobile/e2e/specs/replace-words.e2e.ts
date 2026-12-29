// Replacing the 24 words, against a real hub: a person learns that somebody
// signed in with their words, replaces them on the device that created the
// account, and whoever has only the old ones is out.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectTabs,
  newProfile,
  openApp,
  shownPhrase,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("new words lock out whoever learned the old ones", async ({ page, newContext, shoot }) => {
  test.slow();
  const check = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const next = page.getByRole("button", { name: text("replace.next") });
  const signIn = async (on: Page, words: string) => {
    await on.getByTestId("phrase").fill(words);
    await on.getByRole("button", { name: text("signIn.submit") }).click();
  };
  const startSignIn = async () => {
    const on = await (await newContext()).newPage();
    await openApp(on);
    await on.getByRole("link", { name: text("welcome.signIn") }).click();
    return on;
  };
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, newProfile());
  const old = await confirmRecovery(page);

  const thief = await startSignIn();
  await signIn(thief, old);
  await expectTabs(thief);
  await page.reload();
  await page.getByRole("button", { name: text("devices.someoneElse") }).click();
  // The address names the device that somebody else signed in on, and nothing else.
  const steps = /\/new-recovery-words\?without=[0-9a-f]{64}$/;
  await expect(page).toHaveURL(steps);
  await expect(page.getByTestId("phrase")).toBeVisible();
  await check(page, "replace the words");
  await page.getByTestId("phrase").fill(old);
  await next.click();
  const [goes] = text("replace.goes", { date: new Date(0) }).split("1 January");
  await expect(page.getByText(goes ?? "", { exact: false })).toBeVisible();
  await expect(page.getByTestId("keep-device")).toHaveCount(0);
  await check(page, "devices that stay signed in");
  await next.click();
  await expect(page.locator(":focus")).toHaveText(text("replace.newTitle"));
  await check(page, "new words hidden");
  await page.getByRole("button", { name: text("recovery.show") }).click();
  const fresh = await shownPhrase(page);
  await page.getByRole("button", { name: text("recovery.written") }).click();
  await page.getByTestId("phrase").fill(fresh);
  await page.getByRole("button", { name: text("replace.finish") }).click();
  await expect(page.getByText(text("replace.replacedHelp"))).toBeVisible();
  await check(page, "words replaced");
  // The whole address: a word of the phrase, such as "over", can stand in it by chance.
  await expect(page).toHaveURL(steps);
  expect(JSON.stringify(await stored(page))).not.toContain(fresh);
  await page.getByRole("button", { name: text("replace.done") }).click();
  await expectTabs(page);
  // The device that replaced the words has nothing more to be told of it.
  await page.reload();
  await expectTabs(page);
  await expect(page.getByTestId("account-notice")).toHaveCount(0);

  await thief.reload();
  await expect(thief.getByText(text("stopped.replaced"))).toBeVisible();
  await check(thief, "signed out by new words");

  const phone = await startSignIn();
  await signIn(phone, old);
  const [refused] = text("signIn.error.replaced", { date: new Date(0) }).split("1 January");
  await expect(phone.getByText(refused ?? "", { exact: false })).toBeVisible();
  await signIn(phone, fresh);
  await expectTabs(phone);
  await openApp(phone, "/signed-in-devices");
  await phone.getByRole("link", { name: text("replace.title") }).click();
  await expect(phone.getByText(text("replace.tooNewHelp"))).toBeVisible();
  await check(phone, "words that a new device cannot replace yet");
});
