// A key file against a real hub, in browsers on an address in numbers, where
// there are no passkeys: made and read back, used where nothing is known of
// the account, and worthless once it is removed.

import { readFile } from "node:fs/promises";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectProfileHeader,
  expectTabs,
  newProfile,
  openApp,
  openProfile,
  putPhraseOff,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

const press = (page: Page, id: Parameters<typeof text>[0]) =>
  page.getByRole("button", { name: text(id), exact: true }).click();

/** Chooses `path` in the dialog that the button `id` opens. */
async function choose(page: Page, id: Parameters<typeof text>[0], path: string) {
  const dialog = page.waitForEvent("filechooser");
  await press(page, id);
  await (await dialog).setFiles(path);
}

/** Looks at a page in both widths, and walks it. */
const checks =
  (shoot: (on: Page, name: string) => Promise<unknown>) => async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    const size = on.viewportSize();
    if (size === null) throw new Error("the page has no size");
    await on.setViewportSize({ width: 195, height: 422 });
    await expectNoHorizontalOverflow(on, `${name} at 195`);
    await shoot(on, `${name} at 195`);
    await on.setViewportSize(size);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };

test("a key file is the first way into an account, also where the app ended before the file was tried", async ({
  page,
  newContext,
  shoot,
}) => {
  const check = checks(shoot);
  const profile = newProfile();
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, profile);
  await putPhraseOff(page);
  await expectTabs(page);
  await openApp(page, "/passkeys");
  // The check at each start leaves the words where nothing is on the list.
  await putPhraseOff(page);
  await check(page, "first key file offered");
  const saved = page.waitForEvent("download");
  await press(page, "keyFile.make");
  const path = await (await saved).path();
  await choose(page, "keyFile.choose", path);
  await expect(page.getByText(text("keyFile.connectFirstBody"))).toBeVisible();
  await check(page, "first key file to add");

  // The hub takes the list and never hears that the file opened the account.
  const opened = "**/identity/openers/opened";
  await page.route(opened, (route) => route.abort("connectionreset"));
  await press(page, "keyFile.connect");
  await expect(page.getByTestId("passkey")).toHaveCount(1);
  await expect(page.getByText(text("problem.unreachable"))).toBeVisible();
  await check(page, "first key file not tried");
  await page.unroute(opened);
  await openApp(page);
  const heading = page.getByRole("heading", { name: text("keyFile.check.title") });
  await expect(heading).toBeVisible();
  await check(page, "key file asked for at the start");
  await choose(page, "keyFile.choose", path);
  await expectTabs(page);

  // The browser holds no key any more, so it asks for nothing and shows no words.
  await openApp(page, "/account");
  await expect(page.getByText(text("account.phraseKept"))).toBeVisible();
  const other = await (await newContext()).newPage();
  await openApp(other);
  await other.getByRole("link", { name: text("welcome.signIn") }).click();
  await choose(other, "keyFile.signIn", path);
  await expectTabs(other);
  await openProfile(other);
  await expectProfileHeader(other, profile);
});

test("a key file signs in a browser that knows nothing, until another one removes it", async ({
  page,
  newContext,
  shoot,
}) => {
  const check = checks(shoot);
  const profile = newProfile();
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, profile);
  const phrase = await confirmRecovery(page);
  await openApp(page, "/passkeys");
  await expect(page.getByText(text("keyFile.risk"))).toBeVisible();
  await check(page, "key file offered");

  const saved = page.waitForEvent("download");
  await press(page, "keyFile.make");
  const download = await saved;
  expect(download.suggestedFilename()).toMatch(/^whitespace-key-[0-9a-f]{4}\.txt$/);
  const path = await download.path();
  const written = await readFile(path, "utf8");
  expect(written).toContain(text("keyFile.notice"));
  expect(written).not.toContain(profile.handle);
  await check(page, "key file to read back");
  await choose(page, "keyFile.choose", path);
  await expect(page.getByText(text("keyFile.connectWordsBody"))).toBeVisible();
  await check(page, "key file to add");
  await page.getByTestId("phrase").fill(phrase);
  await press(page, "keyFile.connect");
  const listed = page.getByTestId("passkey");
  await expect(listed).toHaveCount(1);
  await expect(listed).toContainText(download.suggestedFilename());
  await check(page, "key file on the list");

  // The page for somebody whose phone has another reader. One file is not enough for it.
  await page.getByRole("link", { name: text("away.title") }).click();
  await page.getByRole("checkbox", { name: download.suggestedFilename() }).click();
  await check(page, "key off the phone");
  await choose(page, "away.tryFile", path);
  await expect(page.getByRole("button", { name: text("away.tryFile") })).toBeHidden();
  await expect(page.getByText(text("away.newNotYet"))).toBeVisible();
  await openApp(page, "/passkeys");

  const signIn = async () => {
    const other = await (await newContext()).newPage();
    await openApp(other);
    await other.getByRole("link", { name: text("welcome.signIn") }).click();
    return other;
  };
  const other = await signIn();
  await check(other, "ways to sign in");
  await choose(other, "keyFile.signIn", path);
  await expectTabs(other);
  await openProfile(other);
  await expectProfileHeader(other, profile);

  // Somebody else may have the file. It makes the key that only itself opens, and the words end.
  await press(page, "keyFile.remove");
  await page.getByRole("link", { name: text("passkeys.somebodyElse") }).click();
  await expect(page.getByText(text("replace.bodyPasskey"))).toBeVisible();
  await press(page, "replace.next");
  await page.getByTestId("keep-passkey").click();
  await check(page, "key file that makes a new key");
  await choose(page, "replace.withKeyFile", path);
  await expect(page.getByText(text("replace.replacedPasskeyHelp"))).toBeVisible();
  await press(page, "replace.done");
  // The way back is under way after the press, and would end the next one.
  await page.waitForURL("**/passkeys");

  // It puts another file on the list, which takes it off.
  await openApp(page, "/passkeys");
  const savedNext = page.waitForEvent("download");
  await press(page, "keyFile.make");
  const nextDownload = await savedNext;
  const next = await nextDownload.path();
  await choose(page, "keyFile.choose", next);
  await press(page, "keyFile.instead");
  await check(page, "key file that adds another one");
  await choose(page, "keyFile.choose", path);
  await expect(listed).toHaveCount(2);
  const first = listed.filter({ hasText: download.suggestedFilename() });
  await first.getByRole("button", { name: text("keyFile.remove") }).click();
  await press(page, "passkeys.nobodyElse");
  await press(page, "keyFile.instead");
  await choose(page, "keyFile.choose", next);
  await expect(listed).toHaveCount(1);
  await expect(listed).toContainText(nextDownload.suggestedFilename());
  const late = await signIn();
  await choose(late, "keyFile.signIn", path);
  await expect(late.getByText(text("keyFile.error.no_account"))).toBeVisible();
  await check(late, "key file that opens nothing");
});
