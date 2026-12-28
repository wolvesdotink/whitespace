// packages/crypto/src/passkey.ts against the browser's own WebAuthn, with
// Chromium's virtual authenticator in place of a person and a provider. No
// screen uses it yet, so the page is empty and takes the sources of the package alone.

import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import type * as PasskeyModule from "@whitespace/crypto/passkey";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";

const sources = join(appDir, "../../packages/crypto/src");
// Passkeys refuse an address in numbers, and Chromium takes this name as secure.
const PAGE = "http://localhost/";

declare global {
  interface Window {
    passkeys: PasskeyModule.Passkeys;
  }
}

/** A page with `window.passkeys`, and an authenticator that always says yes. */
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
  const devtools = await page.context().newCDPSession(page);
  await devtools.send("WebAuthn.enable");
  const { authenticatorId } = await devtools.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      ctap2Version: "ctap2_1",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      hasPrf,
      isUserVerified: true,
    },
  });
  await page.addScriptTag({
    type: "module",
    content: `import { browserPasskeys } from "/passkey.ts"; window.passkeys = browserPasskeys("${host}");`,
  });
  await page.waitForFunction(() => window.passkeys !== undefined);
  /** Whether the person proves who they are at the next sheet. */
  const verified = (isUserVerified: boolean) =>
    devtools.send("WebAuthn.setUserVerified", { authenticatorId, isUserVerified });
  return { verified };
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
