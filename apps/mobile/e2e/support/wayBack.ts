// An account with an address that opens a way back, and the mails about it,
// which the test hub writes to the file of `WS_TEST_HUB_MAILS`.

import { existsSync, readFileSync } from "node:fs";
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
import { expect } from "../fixtures";
import type { Stack } from "../harness/stack";
import { openApp, type Profile } from "./app";
import { answered } from "./collaboration";
import { text } from "./messages";

/** The code that somebody gets who is signed in nowhere. */
export const START_CODE = /(?<=get back into the account: )\d{8}/;
export const LAST_CODE = /(?<=code for the last step: )\d{8}/;

/** What `pattern` finds in the last mail of the file `mails` to `address` that holds it, once that is not `old`. */
export async function mailed(
  mails: string,
  address: string,
  pattern: RegExp,
  old?: string,
): Promise<string> {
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
export async function accountWith(stack: Stack, mails: string, address: string, profile: Profile) {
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
  const code = await mailed(mails, address, /\b\d{8}\b/);
  const sent = await sendAddress(crypto, { ...options, signed: signed.signed, code });
  if (!sent.ok) throw new Error(sent.step);
}

/** To the page of the way back, as somebody without an account goes. */
export async function openWayBack(
  page: Page,
  link: "wayBack.cannot" | "wayBack.show",
  url?: string,
): Promise<void> {
  await openApp(page, url);
  await page.getByRole("link", { name: text("welcome.signIn") }).click();
  await page.getByRole("link", { name: text(link) }).click();
}
