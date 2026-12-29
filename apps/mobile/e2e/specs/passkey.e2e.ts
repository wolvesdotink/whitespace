// Passkeys against the browser's own WebAuthn, with Chromium's virtual
// authenticator in place of a person and a provider: packages/crypto/src/passkey.ts
// alone on an empty page, and an account that signs up and in with one.

import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import type * as PasskeyModule from "@whitespace/crypto/passkey";
import { expect, namedUrl, test } from "../fixtures";
import { appDir } from "../harness/paths";
import {
  appReady,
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
  openWords,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

const sources = join(appDir, "../../packages/crypto/src");
// Passkeys refuse an address in numbers, and Chromium takes this name as secure.
const PAGE = "http://localhost/";

declare global {
  interface Window {
    passkeys: PasskeyModule.Passkeys;
  }
}

/** A page with `window.passkeys` and an authenticator. */
async function open(page: Page, { hasPrf = true, host = "localhost" } = {}) {
  await page.route("**/*", (route) => {
    const { pathname } = new URL(route.request().url());
    if (!pathname.endsWith(".ts")) {
      return route.fulfill({
        contentType: "text/html",
        body: "<!doctype html><title>Passkeys</title>",
      });
    }
    const body = stripTypeScriptTypes(readFileSync(join(sources, pathname), "utf8"));
    return route.fulfill({ contentType: "text/javascript", body });
  });
  await page.goto(PAGE);
  const { devtools, authenticatorId } = await authenticator(page, { hasPrf });
  await page.addScriptTag({
    type: "module",
    content: `import { browserPasskeys } from "/passkey.ts"; window.passkeys = browserPasskeys("${host}");`,
  });
  await page.waitForFunction(() => window.passkeys !== undefined);
  /** Whether the person proves who they are at the next sheet. */
  const verified = (isUserVerified: boolean) =>
    devtools.send("WebAuthn.setUserVerified", { authenticatorId, isUserVerified });
  /** Whether the person answers a sheet at all. */
  const touches = (enabled: boolean) =>
    devtools.send("WebAuthn.setAutomaticPresenceSimulation", { authenticatorId, enabled });
  return { verified, touches };
}

const AUTHENTICATOR = {
  protocol: "ctap2",
  ctap2Version: "ctap2_1",
  transport: "internal",
  hasResidentKey: true,
  hasUserVerification: true,
  hasPrf: true,
  isUserVerified: true,
} as const;

/** An authenticator for `page`, whose person proves who they are unless told otherwise. axe ends it. */
async function authenticator(page: Page, { hasPrf = true, isUserVerified = true } = {}) {
  const devtools = await page.context().newCDPSession(page);
  await devtools.send("WebAuthn.enable");
  const { authenticatorId } = await devtools.send("WebAuthn.addVirtualAuthenticator", {
    options: { ...AUTHENTICATOR, hasPrf, isUserVerified },
  });
  return { devtools, authenticatorId };
}

/** Makes a passkey for the account of 16 times `account`. */
const create = (page: Page, account: number, existing: number[][] = []) =>
  page.evaluate(
    async ([account, existing]) => {
      const made = await window.passkeys.create({
        account: new Uint8Array(16).fill(account),
        name: `person${account}`,
        existing: existing.map((id) => new Uint8Array(id)),
      });
      return made.ok ? { id: [...made.id], secret: made.secret && [...made.secret] } : made.reason;
    },
    [account, existing] as const,
  );

const use = (page: Page, ids?: number[][]) =>
  page.evaluate(async (ids) => {
    const used = await window.passkeys.open(ids?.map((id) => new Uint8Array(id)));
    if (!used.ok) return used.reason;
    return { id: [...used.id], account: [...(used.account ?? [])], secret: [...used.secret] };
  }, ids);

test("a passkey gives the same secret each time, and each one its own", async ({ page }) => {
  await open(page);
  const first = await create(page, 1);
  const second = await create(page, 2);
  if (typeof first === "string" || typeof second === "string") throw new Error("no passkey");

  const used = await use(page, [first.id]);
  if (typeof used === "string") throw new Error(used);
  expect(used.id).toEqual(first.id);
  expect(used.account).toEqual(Array(16).fill(1));
  expect(used.secret).toHaveLength(32);
  expect(await use(page, [first.id])).toEqual(used);
  // At creation it comes or it does not, and is never another one.
  expect([null, used.secret]).toContainEqual(first.secret);

  // Without a list, any passkey of the host does.
  const any = await use(page);
  if (typeof any === "string") throw new Error(any);
  expect([first.id, second.id]).toContainEqual(any.id);
  const other = await use(page, [second.id]);
  if (typeof other === "string") throw new Error(other);
  expect(other.secret).not.toEqual(used.secret);
});

test("a provider that has a passkey of the account makes no second one", async ({ page }) => {
  await open(page);
  const first = await create(page, 1);
  if (typeof first === "string") throw new Error(first);
  expect(await create(page, 1, [first.id])).toBe("already_there");
});

test("a person who does not prove who they are gets no secret", async ({ page }) => {
  const { verified } = await open(page);
  const first = await create(page, 1);
  if (typeof first === "string") throw new Error(first);
  await verified(false);
  expect(await use(page, [first.id])).toBe("dismissed");
});

test("a page ends its question while the browser still asks, and can ask again", async ({
  page,
}) => {
  const { touches } = await open(page);
  const made = await create(page, 1);
  if (typeof made === "string") throw new Error(made);
  await touches(false);
  const waiting = page.evaluate(async () => {
    const open = window.passkeys.open();
    window.passkeys.question.close();
    return open;
  });
  expect(await waiting).toEqual({ ok: false, reason: "dismissed" });
  await touches(true);
  expect(await use(page, [made.id])).toMatchObject({ id: made.id });
});

test("a provider without the PRF is told apart", async ({ page }) => {
  await open(page, { hasPrf: false });
  const made = await create(page, 1);
  if (typeof made === "string") throw new Error(made);
  expect(made.secret).toBeNull();
  expect(await use(page, [made.id])).toBe("no_secret");
});

test("a page gets no passkey of another host", async ({ page, guard }) => {
  await open(page, { host: "app.example" });
  expect(await use(page)).toBe("failed");
  // Chromium asks that host whether it allows the page. The app's own host is the page's.
  expect((await guard.settle()).foreign).toEqual(["CONNECT app.example:443"]);
});

test("a passkey made at the sign-up opens the account at the next start, gives it a new key, and signs in a browser that knows nothing of it", async ({
  page,
  stack,
  shoot,
}) => {
  const check = async (name: string, on = page) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const profile = newProfile();
  const url = namedUrl(stack);
  await openApp(page, url);
  await createAccount(page);
  await check("profile step before a passkey");
  await page.getByTestId("profile-handle").fill(profile.handle);
  await page.getByTestId("profile-name").fill(profile.name);
  // The first sheet gives nothing, as when the person closes it.
  await authenticator(page, { isUserVerified: false });
  await page.getByRole("button", { name: text("profileSetup.savePasskey") }).click();
  await expect(page.getByText(text("passkey.error.dismissed"))).toBeVisible();
  // The button that opened the sheet is gone, and another closed sheet gives it back.
  await expect(page.getByTestId("keep-account").locator(":focus")).toContainText(
    text("passkey.save.title"),
  );
  await page.getByRole("button", { name: text("passkey.save.press") }).press("Enter");
  await expect(page.getByRole("button", { name: text("passkey.save.press") })).toBeFocused();
  await check("no passkey yet");
  const { devtools, authenticatorId } = await authenticator(page);
  // The page here is open, so another tab makes no passkey beside it.
  const beside = await page.context().newPage();
  await openApp(beside, url);
  await expect(beside.getByText(text("passkey.error.other_tab"))).toBeVisible();
  await beside.close();
  await page.getByRole("button", { name: text("passkey.save.press") }).click();
  await expectTabs(page);

  // This browser keeps the key until it has seen the passkey open the account.
  await page.reload();
  await appReady(page);
  await expect(page.getByRole("heading", { name: text("passkey.check.title") })).toBeVisible();
  await shoot(page, "check of the passkey");
  await page.getByRole("button", { name: text("passkey.use.press") }).click();
  await expectTabs(page);
  await page.reload();
  await appReady(page);
  await expectTabs(page);

  // The passkey makes a new key for the account, and is what opens it from then on.
  const choose = async (on: Page) => {
    await openApp(on, new URL("/new-recovery-words", url).href);
    await expect(on.getByText(text("replace.bodyPasskey"))).toBeVisible();
    await on.getByRole("button", { name: text("replace.next") }).click();
    await expect(on.getByRole("button", { name: text("replace.withPasskey") })).toBeDisabled();
    await on.getByTestId("keep-passkey").click();
  };
  // In a tab of its own, since axe ends the authenticator of the page that it looks at.
  const looked = await page.context().newPage();
  await choose(looked);
  await check("passkeys and devices that stay", looked);
  await looked.close();
  await choose(page);
  await page.getByRole("button", { name: text("replace.withPasskey") }).click();
  await expect(page.getByText(text("replace.replacedPasskeyHelp"))).toBeVisible();
  await shoot(page, "new key made");
  await page.getByRole("button", { name: text("replace.done") }).click();
  await expectTabs(page);

  // A security key gets another passkey, which the first one puts on the list and takes off again.
  const passkeysUrl = new URL("/passkeys", url).href;
  const list = await page.context().newPage();
  await openApp(list, passkeysUrl);
  await expect(list.getByTestId("passkey")).toHaveCount(1);
  await check("your passkeys", list);
  await list.close();
  await openApp(page, passkeysUrl);
  // The person touches the one that they mean.
  const touches = (which: string, enabled: boolean) =>
    devtools.send("WebAuthn.setAutomaticPresenceSimulation", { authenticatorId: which, enabled });
  await touches(authenticatorId, false);
  const other = await devtools.send("WebAuthn.addVirtualAuthenticator", {
    options: { ...AUTHENTICATOR, transport: "usb" },
  });
  await page.getByRole("button", { name: text("passkeys.add") }).click();
  const connect = page.getByRole("button", { name: text("passkeys.connect") });
  const again = page.getByRole("button", { name: text("passkeys.useNew") });
  await expect(connect.or(again)).toBeVisible();
  if (await again.isVisible()) await again.click();
  await expect(connect).toBeVisible();
  await shoot(page, "another passkey made");
  await devtools.send("WebAuthn.removeVirtualAuthenticator", other);
  await touches(authenticatorId, true);
  await connect.click();
  await expect(page.getByTestId("passkey")).toHaveCount(2);
  const unused = page.getByTestId("passkey").filter({ hasText: text("replace.passkeyUnused") });
  await unused.getByRole("button", { name: text("passkeys.remove") }).click();
  await shoot(page, "a passkey about to go");
  await unused.getByRole("button", { name: text("passkeys.nobodyElse") }).click();
  await unused.getByRole("button", { name: text("passkeys.removeWith") }).click();
  await expect(page.getByTestId("passkey")).toHaveCount(1);
  await expect(unused).toHaveCount(0);

  // The secret of a passkey stays in the authenticator, also where its owner
  // asks for it, so the browser forgets the account and keeps the passkey.
  await devtools.send("Storage.clearDataForOrigin", {
    origin: new URL(url).origin,
    storageTypes: "all",
  });
  await openApp(page, url);
  await expectWelcome(page);
  expect((await stored(page)).keys).toEqual([]);
  await page.getByRole("link", { name: text("welcome.signIn") }).click();
  await expectTabs(page);
  await openProfile(page);
  await expectProfileHeader(page, profile);
  await openAccount(page);
  await expect(page.getByText(text("account.phraseKept"))).toBeVisible();
  await shoot(page, "account opened by the passkey");
});

test("a browser without a passkey asks another one for its own, which then opens the account", async ({
  page,
  stack,
  newContext,
  shoot,
}) => {
  const check = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };
  const press = (on: Page, id: Parameters<typeof text>[0]) =>
    on.getByRole("button", { name: text(id), exact: true }).click();
  // On an address in numbers, where a browser has no passkeys and takes the words.
  await openApp(page);
  await createAccount(page);
  await chooseProfile(page, newProfile());
  const phrase = await confirmRecovery(page);

  const url = namedUrl(stack);
  const other = await (await newContext()).newPage();
  await openApp(other, url);
  await openWords(other);
  await other.getByTestId("phrase").fill(phrase);
  await press(other, "signIn.submit");
  await expectTabs(other);
  const passkeys = new URL("/passkeys", url).href;
  await openApp(other, passkeys);
  await authenticator(other);
  await press(other, "passkey.save.press");
  await press(other, "passkeys.ask");
  await expect(other.getByText(text("passkeys.askedTitle"))).toBeVisible();
  // In a tab of its own, since axe ends the authenticator of the page that it looks at.
  const looked = await other.context().newPage();
  await openApp(looked, passkeys);
  await expect(looked.getByText(text("passkeys.askedTitle"))).toBeVisible();
  await check(looked, "waiting for a passkey");

  await page.reload();
  await appReady(page);
  await check(page, "notice of a wish for a passkey");
  await page.getByRole("link", { name: text("passkeys.answer") }).click();
  await expect(page.getByTestId("passkey-request")).toBeVisible();
  await check(page, "question for a passkey");
  await page.getByTestId("phrase").fill(phrase);
  await press(page, "passkeys.agree");
  await expect(page.getByTestId("passkey")).toHaveCount(1);
  await expect(page.getByTestId("passkey-request")).toHaveCount(0);

  await openApp(looked, passkeys);
  await expect(looked.getByText(text("passkeys.readyTitle"))).toBeVisible();
  await check(looked, "passkey to use once");
  // "Not now" leaves with the panel, and the focus stays on the page. The two tabs share the wish.
  const wish = () => looked.evaluate(() => localStorage.getItem("whitespace.passkeyWish"));
  const kept = await wish();
  await press(looked, "passkeys.later");
  await expect(looked.getByTestId("use-passkey-once")).toHaveCount(0);
  await expect(looked.locator(":focus")).toHaveCount(1);
  expect(await wish()).toBeNull();
  await looked.evaluate((value) => {
    localStorage.setItem("whitespace.passkeyWish", String(value));
  }, kept);
  await looked.close();
  await expect(other.getByTestId("passkey")).toHaveCount(0);
  await press(other, "passkeys.lookAgain");
  await expect(other.getByText(text("replace.passkeyUnused"))).toBeVisible();
  await press(other, "passkeys.useNew");
  await expect(other.getByRole("button", { name: text("passkeys.add") })).toBeEnabled();
  await expect(other.getByText(text("replace.passkeyUnused"))).toHaveCount(0);
});
