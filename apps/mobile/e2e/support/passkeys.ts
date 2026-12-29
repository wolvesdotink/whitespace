// Chromium's virtual authenticator, in place of a person and a provider.

import type { Page } from "@playwright/test";

export const AUTHENTICATOR = {
  protocol: "ctap2",
  ctap2Version: "ctap2_1",
  transport: "internal",
  hasResidentKey: true,
  hasUserVerification: true,
  hasPrf: true,
  isUserVerified: true,
} as const;

/** An authenticator for `page`, whose person proves who they are unless told otherwise. axe ends it. */
export async function authenticator(page: Page, { hasPrf = true, isUserVerified = true } = {}) {
  const devtools = await page.context().newCDPSession(page);
  await devtools.send("WebAuthn.enable");
  const { authenticatorId } = await devtools.send("WebAuthn.addVirtualAuthenticator", {
    options: { ...AUTHENTICATOR, hasPrf, isUserVerified },
  });
  return { devtools, authenticatorId };
}
