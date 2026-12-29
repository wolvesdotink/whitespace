// The way back by mail against the test hub, from the address to the last step.

import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createApiClient } from "@whitespace/api-client";
import {
  fromBase64,
  fromHex,
  type NewRecoveryConsent,
  type RootKey,
  systemClock,
  toBase64Url,
  type UnixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, clientOf } from "./accounts.ts";
import type { TestHub } from "./hub.ts";

/** Asks `read` until it has an answer. Jest ends a test that never gets one. */
export async function until<T>(read: () => Promise<T | undefined>): Promise<T> {
  for (;;) {
    const found = await read();
    if (found !== undefined) return found;
    // check-allow(test-clock): it asks again until the hub has done its work.
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

export function done<T>(answer: { ok: true; data: T } | { ok: false; error: Error }): T {
  if (!answer.ok) throw answer.error;
  return answer.data;
}

const sent = ({ envelope, salt }: NewRecoveryConsent) => ({
  consent: toBase64Url(envelope),
  salt: toBase64Url(salt ?? new Uint8Array()),
});

/** The mails of a hub that starts with `env`, on which a way back is open at once. */
export class WayBack {
  readonly #folder = mkdtempSync(join(tmpdir(), "ws-mails-"));
  readonly #mails = join(this.#folder, "mails");
  readonly env = { WS_TEST_HUB_MAILS: this.#mails, WS_TEST_HUB_WAY_BACK_OPENS: "yes" };

  remove(): void {
    rmSync(this.#folder, { recursive: true });
  }

  /** The code in the mail with a code that came to `address` as number `count`. */
  #code(address: string, count: number): Promise<string> {
    return until(async () => {
      const lines = readFileSync(this.#mails, { encoding: "utf8", flag: "a+" }).split("\n");
      const mails = lines.filter(Boolean).map((line) => JSON.parse(line));
      const texts = mails.filter(({ to }) => to === address).map(({ text }) => String(text));
      return texts.flatMap((text) => /\b\d{8}\b/.exec(text)?.[0] ?? [])[count - 1];
    });
  }

  /**
   * Gives the account of `old` a new root key by mail, for a person who has
   * neither that device nor `lost`. `meanwhile` runs while the way back is
   * open. Answers the new device and `root`, and the date it signed.
   */
  async comeBack(
    crypto: WhitespaceCrypto,
    hub: TestHub,
    old: Account,
    lost: RootKey,
    meanwhile: () => Promise<void> = async () => {},
  ): Promise<{ readonly device: Account; readonly root: RootKey; readonly signedAt: UnixSeconds }> {
    const { account, accountText } = old.session;
    const path = { account: accountText };
    const address = `${accountText}@mail.example`;
    /** The first consent of `root`: that the mail of `address` opens the way back. */
    const consent = (root: RootKey) =>
      root.signRecoveryConsent({
        before: crypto.noRecoveryConsent(account, hub.rootKey),
        address: { text: address, wayBack: true },
        signedAt: systemClock(),
      });
    const wanted = { address, language: "en" as const };
    done(await old.client.post("/identity/email/codes", { body: wanted }));
    const given = { ...sent(consent(lost)), code: await this.#code(address, 1) };
    done(await old.client.put("/identity/email", { body: given }));

    const stranger = createApiClient({ baseUrl: hub.url });
    done(await stranger.post("/identity/email-requests", { body: wanted }));
    const session = crypto.generateSession(account, hub.rootKey);
    const client = clientOf(hub, session);
    const code = await this.#code(address, 2);
    const begins = { address, code, device_key: toBase64Url(session.deviceKey) };
    done(await client.put("/identity/accounts/{account}/recovery", { path, body: begins }));
    await meanwhile();
    const { to_sign } = done(await client.get("/identity/accounts/{account}/recovery", { path }));
    if (!to_sign) throw new Error("the way back is not open");
    done(await client.post("/identity/accounts/{account}/recovery/codes", { path }));
    const root = crypto.generateRootKey();
    const signedAt = systemClock();
    const recovery = root.recover({
      account,
      hubRootKey: hub.rootKey,
      oldRootKey: lost.verifyingKey,
      previous: null,
      end: to_sign.devices.map(fromHex),
      consent: fromBase64(to_sign.consent),
      signedAt,
    });
    const says = sent(consent(root));
    const body = {
      code: await this.#code(address, 3),
      recovery: toBase64Url(recovery),
      certificate: toBase64Url(root.certifyDevice(account, session.deviceKey, systemClock())),
      email_consent: says.consent,
      email_salt: says.salt,
    };
    done(await client.post("/identity/accounts/{account}/recovery/finish", { path, body }));
    return { device: { session, client }, root, signedAt };
  }
}
