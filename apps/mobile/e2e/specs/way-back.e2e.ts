// The way back by mail against a real hub, up to the wait: a browser that
// knows nothing asks for an account, and the link in the mail stops it.

import { randomUUID } from "node:crypto";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import {
  createAccount,
  finalizeAccount,
  loadCrypto,
  loadRootKey,
  MemorySecretStore,
  sendAddress,
  signAddress,
} from "@whitespace/crypto";
import { acceptedTerms, authorOf } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import type { Stack } from "../harness/stack";
import { newProfile, openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { answered } from "../support/collaboration";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const mails = join(tmpdir(), `ws-mails-${randomUUID()}`);
test.use({ wayBack: true, hubEnv: { WS_TEST_HUB_MAILS: mails } });
test.afterAll(() => rmSync(mails, { force: true }));

/** What `pattern` finds in the last mail to `address` that holds it, once that is not `old`. */
async function mailed(address: string, pattern: RegExp, old?: string): Promise<string> {
  let found: string | undefined;
  await expect
    .poll(() => {
      const lines = existsSync(mails) ? readFileSync(mails, "utf8").split("\n") : [];
      // The hub can be in the middle of the last line.
      for (const line of lines.slice(0, -1)) {
        const { to, text: body } = JSON.parse(line);
        if (to === address) found = pattern.exec(body)?.[0] ?? found;
      }
      return found !== undefined && found !== old;
    })
    .toBe(true);
  return found ?? "";
}

/** An account with a profile, whose root key signed that `address` opens it. */
async function accountWith(stack: Stack, address: string, profile: ReturnType<typeof newProfile>) {
  const crypto = await loadCrypto();
  const store = new MemorySecretStore();
  const options = {
    baseUrl: stack.hubUrl,
    hubRootKey: new Uint8Array(Buffer.from(stack.hubRootKey, "base64url")),
    store,
    allowCleartextSigning: true,
  };
  const created = await createAccount(crypto, {
    ...options,
    ...(await acceptedTerms(stack.hubUrl)),
  });
  if (!created.ok) throw new Error(created.step);
  await finalizeAccount(crypto, store, options.hubRootKey, created.record);
  const { client } = authorOf(crypto, stack.hubUrl, created.session);
  const { handle, name } = profile;
  await answered(client.put("/profiles/me", { body: { handle, display_name: name, bio: null } }));
  await answered(client.post("/identity/email/codes", { body: { address, language: "en" } }));
  const rootKey = await loadRootKey(crypto, store);
  if (rootKey === null) throw new Error("no root key");
  const signed = await signAddress(crypto, {
    ...options,
    rootKey,
    before: null,
    address: { text: address, wayBack: true },
  });
  if (!signed.ok) throw new Error(signed.step);
  const code = await mailed(address, /\b\d{8}\b/);
  const sent = await sendAddress(crypto, { ...options, signed: signed.signed, code });
  if (!sent.ok) throw new Error(sent.step);
}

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
  const openFrom = async (link: "wayBack.cannot" | "wayBack.show", on = page) => {
    await openApp(on);
    await on.getByRole("link", { name: text("welcome.signIn") }).click();
    await on.getByRole("link", { name: text(link) }).click();
  };
  const CODE = /(?<=get back into the account: )\d{8}/;
  const profile = newProfile();
  const address = `${profile.handle}@mail.example`;
  await accountWith(stack, address, profile);

  await openFrom("wayBack.cannot");
  await expect(page).toHaveTitle(text("wayBack.title"));
  await inspect(page, "way back, other ways first");
  await press(text("wayBack.none"));
  await page.getByTestId("way-back-address").fill(address);
  await press(text("wayBack.send"));
  const code = await mailed(address, CODE);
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
  await openFrom("wayBack.show");
  await expect(waits).toBeVisible();

  // The owner asks too, reads that somebody was first, and gets the link again.
  const other = await (await newContext()).newPage();
  await openFrom("wayBack.cannot", other);
  await press(text("wayBack.none"), other);
  await other.getByTestId("way-back-address").fill(address);
  await press(text("wayBack.send"), other);
  await other.getByTestId("way-back-code").fill(await mailed(address, CODE, code));
  await press(text("wayBack.next"), other);
  await inspect(other, "way back, somebody was first");
  const token = await mailed(address, /(?<=\/stop#)\S+/);
  await press(text("wayBack.link"), other);
  await expect(other.getByText(text("wayBack.linkSent"))).toBeVisible();
  await openApp(other, `/stop#${token}`);
  await other.getByRole("button", { name: text("stop.press") }).click();
  await expect(other.getByText(text("stop.stopped"))).toBeVisible();

  await openFrom("wayBack.show");
  await expect(page.getByText(/No request for .* is running from this device/)).toBeVisible();
  await press(text("wayBack.forget"));
  await expect(page.getByRole("button", { name: text("wayBack.none") })).toBeVisible();
});
