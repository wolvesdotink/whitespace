// The recovery phrase from one browser to the next: a person writes the
// words down when they create the account, and signs in with them in a
// browser that has never seen it.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectProfileHeader,
  expectTabs,
  expectWelcome,
  newProfile,
  openAccount,
  openApp,
  openProfile,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("the words written down in one browser open the same account in another @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const check = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const profile = newProfile();
  await openApp(page);
  await createAccount(page);
  await page.getByRole("button", { name: text("recovery.show") }).click();
  await shoot(page, "recovery words");
  await page.getByRole("button", { name: text("recovery.written") }).click();
  await page.getByTestId("phrase").fill("not the words");
  await page.getByRole("button", { name: text("recovery.finish") }).click();
  await expect(page.getByText(text("recovery.checkWrong", { number: 1 }))).toBeVisible();
  await expect(page.getByTestId("phrase")).toBeFocused();
  await shoot(page, "recovery check");
  await page.getByRole("button", { name: text("recovery.again") }).click();
  await page.getByRole("button", { name: text("recovery.hide") }).click();
  const phrase = await confirmRecovery(page);
  await chooseProfile(page, profile);

  const other = await (await newContext()).newPage();
  await openApp(other);
  await expectWelcome(other);
  await other.getByRole("link", { name: text("welcome.signIn") }).click();
  await expect(other.getByTestId("sign-in")).toBeVisible();
  await check(other, "sign in");
  const words = phrase.split(" ");
  await other.getByTestId("sign-in-handle").fill(profile.handle);
  await other.getByTestId("phrase").fill(words.with(6, "wrongly").join(" "));
  const submit = other.getByRole("button", { name: text("signIn.submit") });
  await submit.click();
  await expect(other.getByText(text("signIn.error.wrong_word", { number: 7 }))).toBeVisible();
  await expect(other.getByTestId("phrase")).toBeFocused();
  await check(other, "sign in with a wrong word");
  await other.getByTestId("phrase").fill(phrase);
  await submit.click();
  await expectTabs(other);
  await openProfile(other);
  await expectProfileHeader(other, profile);

  // No word reached the address, and none stays where the site can read it.
  expect(other.url()).not.toContain(words[0]);
  expect(JSON.stringify(await stored(other))).not.toContain(phrase);

  await openAccount(other);
  await expect(other.getByText(text("account.phraseKept"))).toBeVisible();
  await shoot(other, "account with the phrase kept");
  await other.getByRole("button", { name: text("account.delete") }).click();
  await other
    .getByTestId("delete-account")
    .getByRole("button", { name: text("deleteAccount.delete") })
    .click();
  await expect(other.getByTestId("phrase")).toBeVisible();
  await check(other, "delete asks for the phrase");
  await other.getByTestId("phrase").fill("not the words");
  await other.getByRole("button", { name: text("deleteAccount.confirmDelete") }).click();
  await expect(other.getByTestId("confirm")).toContainText(
    text("signIn.error.wrong_word", { number: 1 }),
  );
  await expect(other.getByTestId("phrase")).toBeFocused();
});
