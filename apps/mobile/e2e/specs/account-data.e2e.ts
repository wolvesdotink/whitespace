// The account's data: the export downloads one file the app checked, and
// the deletion, behind a typed handle while this browser holds the root key,
// ends on the signed-out screen in every open tab and leaves the key there.

import { readFile } from "node:fs/promises";
import type { Page } from "@playwright/test";
import type { Locale } from "@whitespace/i18n";
import { expect, test } from "../fixtures";
import {
  appReady,
  chooseProfile,
  createAccount,
  expectTabs,
  isolated,
  keepWayIn,
  newProfile,
  openAccount,
  openApp,
  openProfile,
  putPhraseOff,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";
import { stored } from "../support/storage";

type Line = { type?: unknown; section?: unknown; kind?: unknown; records?: unknown };

/** One line of the bundle, read as JSON. */
function lineOf(text: string): Line {
  const value: unknown = JSON.parse(text);
  if (typeof value !== "object" || value === null) throw new Error(`not an object: ${text}`);
  return value;
}

/** From the profile tab: the account screen, then the screen behind `button`. */
async function openFromAccount(page: Page, button: "account.export" | "account.delete") {
  await openAccount(page);
  await page.getByRole("button", { name: text(button) }).click();
  await expect(
    page.getByTestId(button === "account.export" ? "export-data" : "delete-account"),
  ).toBeVisible();
}

/** Every check a new screen gets: both schemes, Tab, axe and the width. */
async function check(page: Page, shoot: (page: Page, name: string) => Promise<void>, name: string) {
  await expectNoHorizontalOverflow(page, name);
  await shoot(page, name);
  await walkScreen(page, name);
  await expectAccessible(page, name);
}

test("the export downloads one checked file and keeps nothing in the browser", async ({
  page,
  stack,
  shoot,
}) => {
  // The page's timers wait for the test, so it can see when the download's
  // address ends.
  await page.clock.install();
  // Each address the page makes for a download, and when it revokes it,
  // by the page's clock. The app makes one for an image too, as it starts.
  await page.addInitScript(() => {
    const made: { url: string; at: number }[] = [];
    const revoked: { url: string; at: number }[] = [];
    const create = URL.createObjectURL.bind(URL);
    const revoke = URL.revokeObjectURL.bind(URL);
    URL.createObjectURL = (blob) => {
      const url = create(blob);
      const isImage = blob instanceof Blob && blob.type.startsWith("image/");
      if (!isImage) made.push({ url, at: Date.now() }); // check-allow(test-clock): the page clock the test installed.
      return url;
    };
    URL.revokeObjectURL = (url) => {
      revoked.push({ url, at: Date.now() }); // check-allow(test-clock): the page clock the test installed.
      revoke(url);
    };
    Object.assign(window, { madeObjectUrls: made, revokedObjectUrls: revoked });
  });
  const profile = await signedInAccount(page);
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  await writePost(page, "A post for the export.");
  await openProfile(page);
  await openAccount(page);
  // One title, and a heading of the next level for each part.
  const accountScreen = page.getByTestId("account");
  await expect(accountScreen.locator("h1")).toHaveText([text("account.title")]);
  await expect(accountScreen.locator("h2")).toHaveText([
    text("notifications.title"),
    text("account.devicesTitle"),
    text("account.keepTitle"),
    text("quality.accountTitle"),
    text("account.privacyTitle"),
    text("account.withOthersTitle"),
    text("statements.accountTitle"),
    text("account.dataTitle"),
    text("legal.accountTitle"),
    text("account.deviceTitle"),
  ]);
  await check(page, shoot, "account");
  const before = await stored(page);

  await page.getByRole("button", { name: text("account.export") }).click();
  await expect(page.getByTestId("export-data")).toBeVisible();
  await expect(page.getByText(text("exportData.notBackup"))).toBeVisible();
  await check(page, shoot, "export");

  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: text("exportData.export") }).click();
  const file = await download;
  const name = file.suggestedFilename();
  expect(name).toMatch(new RegExp(`^whitespace-export-${account}-\\d{4}-\\d{2}-\\d{2}\\.jsonl$`));
  const path = await file.path();
  const lines = (await readFile(path, "utf8")).trimEnd().split("\n").map(lineOf);
  expect(lines[0]).toMatchObject({ type: "header", account });
  expect(lines.filter((l) => l.section === "posts" && l.kind === "post")).toHaveLength(1);
  const end = lines.at(-1);
  expect(end).toMatchObject({ type: "end" });

  const saved = page.getByTestId("export-saved");
  await expect(saved).toHaveText(
    text("exportData.saved", {
      name,
      records: typeof end?.records === "number" ? end.records : -1,
    }),
  );
  // The press that made the file leaves its answer in view.
  await expect(saved).toBeInViewport({ ratio: 1 });
  await expectAnnounced(page, "announcements", text("exportData.announced", { name }));
  await check(page, shoot, "export saved");

  // The export went to the download and nowhere the site can read it again:
  // not IndexedDB, web storage or the Cache API.
  const after = await stored(page);
  expect(after).toEqual(before);
  expect(JSON.stringify(after)).not.toContain("A post for the export.");
  // The download's address holds the file for a minute (DOWNLOAD_URL_LIFETIME_MS
  // in src/session/environment.ts), and is revoked then.
  await page.clock.runFor(60_000);
  const lifetimes = await page.evaluate(() => {
    const list = (name: string): { url: string; at: number }[] => {
      const value: unknown = Reflect.get(window, name);
      return Array.isArray(value) ? value : [];
    };
    const revoked = list("revokedObjectUrls");
    return list("madeObjectUrls").map(({ url, at }) => {
      const end = revoked.find((entry) => entry.url === url);
      return end === undefined ? null : end.at - at;
    });
  });
  expect(lifetimes).toHaveLength(1);
  expect(lifetimes[0]).toBeGreaterThanOrEqual(60_000);
  expect(lifetimes[0]).toBeLessThan(61_000);
});

test("the deletion asks for the handle, then signs out every tab and keeps the root key", async ({
  page,
  shoot,
}) => {
  // Without the words on paper, this browser still holds the root key.
  const profile = newProfile();
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, profile);
  await putPhraseOff(page);
  const other = await page.context().newPage();
  await openApp(other);
  await putPhraseOff(other);
  await expectTabs(other);

  await openProfile(page);
  await openFromAccount(page, "account.delete");
  const deletion = page.getByTestId("delete-account");
  await expect(deletion.locator("h1")).toHaveText([text("deleteAccount.title")]);
  await expect(deletion.locator("h2")).toHaveText([
    text("deleteAccount.goesTitle"),
    text("deleteAccount.moneyTitle"),
    text("deleteAccount.staysTitle"),
  ]);
  // Each list is a list for a screen reader, one fact per item, in order,
  // and the bullets are not read.
  await expect(page.getByTestId("delete-goes").getByRole("listitem")).toContainText([
    text("deleteAccount.goesDevices"),
    text("deleteAccount.goesShown"),
    text("deleteAccount.goesData"),
    text("deleteAccount.goesMedia"),
  ]);
  await expect(page.getByTestId("delete-money").getByRole("listitem")).toContainText([
    text("deleteAccount.moneyBack"),
    text("deleteAccount.moneyOut"),
    text("deleteAccount.moneyMonthly"),
  ]);
  await expect(page.getByTestId("delete-stays").getByRole("listitem")).toContainText([
    text("deleteAccount.staysTerms"),
    text("deleteAccount.staysMessages"),
    text("deleteAccount.staysAccount"),
    text("deleteAccount.staysKeys"),
    text("deleteAccount.staysHandle"),
    text("deleteAccount.staysBackups"),
  ]);
  await check(page, shoot, "delete");

  await page.getByRole("button", { name: text("deleteAccount.delete") }).click();
  await expect(page.getByTestId("confirm-question")).toBeFocused();
  const field = page.getByLabel(
    text("deleteAccount.typeHandle", { handle: isolated(`@${profile.handle}`) }),
  );
  const confirm = page.getByRole("button", { name: text("deleteAccount.confirmDelete") });
  await expect(confirm).toBeDisabled();
  await check(page, shoot, "delete confirm");

  const deletions: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname.endsWith("/deletion")) {
      deletions.push(request.url());
    }
  });
  await field.fill(`@${profile.handle.toUpperCase()}`);
  await expect(confirm).toBeEnabled();
  // Enter in the field does not delete: only the button does.
  await field.press("Enter");
  await expect(field).toBeFocused();
  await expect(confirm).toBeEnabled();
  expect(deletions).toEqual([]);
  const atHub = page.waitForResponse(
    (response) =>
      response.request().method() === "POST" &&
      new URL(response.url()).pathname.endsWith("/deletion"),
  );
  await confirm.click();
  const answer = await atHub;
  expect(answer.status(), "a first deletion of the account").toBe(202);
  expect(deletions).toHaveLength(1);

  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("heading", { name: text("signedOut.deletionTitle") })).toBeVisible();
  await expect(page.getByText(text("signedOut.deletionBody"))).toBeVisible();
  await check(page, shoot, "deleted");
  // The other tab heard it.
  await expect(other.getByTestId("signed-out")).toBeVisible();
  await expect(other.getByText(text("signedOut.deletionBody"))).toBeVisible();

  // The root key stays in this browser until the person removes it.
  expect((await stored(page)).keys).toContain("whitespace/secrets/account");
  await page.reload();
  await appReady(page);
  await expect(page.getByText(text("signedOut.deletionBody"))).toBeVisible();
});

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("the account, export and deletion screens read in German and fit 360 wide", async ({
    page,
    shoot,
  }) => {
    const de: Locale = "de";
    const profile = newProfile();
    await openApp(page);
    await createAccount(page, de);
    // The profile step offers the account screen before there is a profile.
    await page.getByRole("button", { name: text("account.title", undefined, de) }).click();
    await expect(page.getByTestId("account")).toBeVisible();
    // The page of the devices, where the words are replaced, comes with the profile.
    await expect(page.getByText(text("account.phraseDue", undefined, de))).toBeVisible();
    await expect(page.getByText(text("account.phraseSeen", undefined, de))).toHaveCount(0);
    await expectNoHorizontalOverflow(page, "account in German");
    await shoot(page, "account in German");
    await page.getByRole("button", { name: text("common.back", undefined, de) }).click();
    await chooseProfile(page, profile, de);
    await keepWayIn(page, de);
    await expectTabs(page, de);
    await openProfile(page, de);
    await page.getByRole("button", { name: text("ownProfile.account", undefined, de) }).click();
    await expect(page.getByText(text("account.phraseSeen", undefined, de))).toBeVisible();

    await page.getByRole("button", { name: text("account.export", undefined, de) }).click();
    await expect(page.getByTestId("export-data")).toBeVisible();
    await expectNoHorizontalOverflow(page, "export in German");
    await shoot(page, "export in German");
    await page.getByRole("button", { name: text("common.back", undefined, de) }).click();

    await page.getByRole("button", { name: text("account.delete", undefined, de) }).click();
    await expect(page.getByTestId("delete-account")).toBeVisible();
    await expectNoHorizontalOverflow(page, "delete in German");
    await shoot(page, "delete in German");
    await page.getByRole("button", { name: text("deleteAccount.delete", undefined, de) }).click();
    await expect(page.getByLabel(text("phrase.field", undefined, de))).toBeVisible();
    await expectNoHorizontalOverflow(page, "delete confirm in German");
    await shoot(page, "delete confirm in German");
  });
});
