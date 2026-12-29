// The email address of the account (identity protocol section 23.1): what the
// hub keeps, checked against what the root key signed, and the next statement.

import { ApiProblem, type components } from "@whitespace/api-client";
import type { CreateAccountOptions, StoredReplacement } from "./account.ts";
import { fromBase64, toBase64Url } from "./bytes.ts";
import { type RecoveryConsent, type RootKey, systemClock, type WhitespaceCrypto } from "./core.ts";
import {
  failed,
  keepNewest,
  type NotRead,
  type NotSignedIn,
  type NotVerified,
  notRead,
  notVerified,
  ownSeen,
} from "./openers.ts";
import { type Own, signedIn, signing } from "./own.ts";

export interface OwnAddress {
  /** As the person typed it. */
  readonly text: string;
  readonly language: components["schemas"]["Language"];
  /** The day it was confirmed, in days since 1 January 1970. */
  readonly confirmedOn: number;
  /**
   * What the root key allows: mails with notices, or also the way back by mail.
   * `null` if the current root key said nothing yet, because the hub could not
   * read the address when that key took over.
   */
  readonly use: "notices" | "way-back" | null;
}

/** The hub's answer about the address of the account. */
export interface AddressState {
  /** `null` without one, and also if it does not fit. */
  readonly address: OwnAddress | null;
  /**
   * `false` if the hub's address is not the one that the root key signed. Then
   * the app shows none as the person's, says so, and signs only for an address
   * that the person types again. Without a statement of the current root key
   * there is nothing to compare: an address is the hub's word alone, with `use`
   * `null`, and this is `true`.
   */
  readonly fits: boolean;
  /** The signed statement itself, or `null` before the first one. `signAddress` takes it. */
  readonly consent: string | null;
  /**
   * The day the hub took that statement, in days since 1 January 1970, or
   * `null` if it does not say. The day in the statement would be the word of
   * whoever held the root key.
   */
  readonly consentedOn: number | null;
}

/** A statement of the root key, as the hub takes it. The salt is for the hub alone. */
export interface SignedAddress {
  readonly consent: string;
  readonly salt: string | null;
}

/**
 * Reads the address of the account and checks it with the root key that this
 * device pinned. The store keeps the newest statement that the device has seen,
 * and an older one is an answer that does not hold. A hub that takes no
 * addresses answers with the problem `email_unavailable`.
 */
export async function readAddress(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<({ readonly ok: true } & AddressState) | NotSignedIn | NotRead | NotVerified> {
  return signedIn(crypto, options, (own) => read(crypto, options, own));
}

async function read(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  signal?: AbortSignal,
): Promise<({ readonly ok: true } & AddressState) | NotRead | NotVerified> {
  for (;;) {
    const newest = await options.store.get("recovery-consent");
    const hub = signing(options, own.session);
    const answer = await hub.get("/identity/email", { ...(signal && { signal }) });
    if (!answer.ok) return notRead(answer.error);
    if (!isAnswer(answer.data)) return notVerified("malformed");
    const { email, consent, consented_on: consentedOn = null } = answer.data;
    const verified = await keep(crypto, options, own, consent, newest);
    // Another tab saw a statement meanwhile, which this answer may be older than.
    if (verified === null) continue;
    if ("ok" in verified) return verified;
    try {
      const says = verified.address;
      const none = { ok: true, address: null, consent, consentedOn } as const;
      if (email === null) return { ...none, fits: says === "none" };
      if (consent !== null && !verified.isFor(email.address, fromBase64(email.salt))) {
        return { ...none, fits: false };
      }
      const address = {
        text: email.address,
        language: email.language,
        confirmedOn: email.confirmed_on,
        use: says === "none" ? null : says,
      };
      return { ok: true, address, fits: true, consent, consentedOn };
    } catch (error: unknown) {
      return failed(error);
    } finally {
      verified.dispose();
    }
  }
}

type Answer = {
  readonly email: components["schemas"]["EmailAddress"] | null;
  readonly consent: string | null;
  readonly consented_on?: number | null;
};

/** The hub sends the first two, each of them or `null`. */
function isAnswer(data: unknown): data is Answer {
  if (typeof data !== "object" || data === null) return false;
  if (!("email" in data && "consent" in data)) return false;
  const { email, consent } = data;
  if (consent !== null && typeof consent !== "string") return false;
  const on = "consented_on" in data ? data.consented_on : null;
  if (on !== null && !Number.isSafeInteger(on)) return false;
  if (email === null) return true;
  return (
    typeof email === "object" &&
    "address" in email &&
    typeof email.address === "string" &&
    "salt" in email &&
    typeof email.salt === "string" &&
    "language" in email &&
    (email.language === "en" || email.language === "de") &&
    "confirmed_on" in email &&
    Number.isSafeInteger(email.confirmed_on)
  );
}

const keep = (
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  consent: string | null,
  newest: Uint8Array | null,
) =>
  keepNewest(crypto, options, own, "recovery-consent", consent, newest, (seen) => {
    // Only a new root key can have said nothing after an earlier one did.
    if (consent === null && seen !== null && lastUse(crypto, options, own, seen) !== null) {
      return notVerified("broken_chain");
    }
    return verifiedConsent(crypto, options, own, consent, seen);
  });

/** What `seen` says, or `null` if the current root key did not sign it. */
function lastUse(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  seen: Uint8Array | null,
): RecoveryConsent["address"] | null {
  const last = seen && verifiedConsent(crypto, options, own, toBase64Url(seen), null);
  if (last === null || "ok" in last) return null;
  const { address } = last;
  last.dispose();
  return address;
}

/** What the root key of the account said in `consent`, or that it said nothing yet. */
function verifiedConsent(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  { session, rootPublic }: Own,
  consent: string | null,
  newest: Uint8Array | null,
): RecoveryConsent | NotVerified {
  if (consent === null) return crypto.noRecoveryConsent(session.account, options.hubRootKey);
  const viewer = crypto.createViewerState(options.hubRootKey, options.clock);
  try {
    viewer.pinOwnRootKey(session.account, rootPublic);
    return viewer.verifyRecoveryConsent(session.account, fromBase64(consent), newest);
  } catch (error: unknown) {
    return failed(error);
  } finally {
    viewer.dispose();
  }
}

export interface SignAddressOptions extends CreateAccountOptions {
  /** The account's root key, opened for this statement. The caller disposes it. */
  readonly rootKey: RootKey;
  /** The statement that comes before, from `readAddress`. The person has seen what it says. */
  readonly before: string | null;
  /** The address as the person typed it, or `null` to have none. */
  readonly address: { readonly text: string; readonly wayBack: boolean } | null;
}

/**
 * Signs which address the account has. It asks the hub nothing, so a lost
 * answer or a wrong code costs nobody a second touch: `sendAddress` sends the
 * same statement again.
 */
export async function signAddress(
  crypto: WhitespaceCrypto,
  options: SignAddressOptions,
): Promise<{ readonly ok: true; readonly signed: SignedAddress } | NotSignedIn | NotVerified> {
  return signedIn(crypto, options, async (own) => {
    const signed = signFor(crypto, options, own, options);
    return "ok" in signed ? signed : { ok: true, signed };
  });
}

function signFor(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  { rootKey, before, address }: Pick<SignAddressOptions, "rootKey" | "before" | "address">,
): SignedAddress | NotVerified {
  const last = verifiedConsent(crypto, options, own, before, null);
  if ("ok" in last) return last;
  try {
    const signedAt = (options.clock ?? systemClock)();
    const made = rootKey.signRecoveryConsent({ before: last, address, signedAt });
    const salt = made.salt && toBase64Url(made.salt);
    made.salt?.fill(0);
    return { consent: toBase64Url(made.envelope), salt };
  } finally {
    last.dispose();
  }
}

/**
 * Sends a statement that `signAddress` signed, with the code from the mail if it
 * is for a new address. The hub takes the one it has as often as it comes.
 */
export async function sendAddress(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & {
    readonly signed: SignedAddress;
    readonly code: string | null;
  },
): Promise<{ readonly ok: true } | NotSignedIn | NotRead> {
  return signedIn(crypto, options, async (own) => {
    const { signed, code } = options;
    const { consent, salt } = signed;
    const body = { consent, ...(salt !== null && { salt }), ...(code !== null && { code }) };
    const sent = await signing(options, own.session).put("/identity/email", { body });
    if (!sent.ok) return notRead(sent.error);
    let kept: RecoveryConsent | NotVerified | null = null;
    while (kept === null) {
      const newest = await options.store.get("recovery-consent");
      kept = await keep(crypto, options, own, consent, newest);
    }
    // If it is not verified, another tab has seen a newer one, or changed the root key.
    if (!("ok" in kept)) kept.dispose();
    return { ok: true };
  });
}

/**
 * How long a change of the root key waits for the address, in milliseconds: at
 * first, and once the hub `insists` on it.
 */
const ADDRESS_WAIT = { first: 5000, insists: 15_000 };

/**
 * What a change to `newRootKey` says of the address: the same one for the same
 * use. The change may be about a thief, so nothing about the address holds it
 * up here. Whatever the hub answers, or if it does not, the change goes on
 * without the address, and `address_unread` says so.
 */
export async function addressForChange(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  newRootKey: RootKey,
  wait: keyof typeof ADDRESS_WAIT = "first",
): Promise<Pick<StoredReplacement, "email" | "address_unread">> {
  const late = new AbortController();
  const timer = setTimeout(() => late.abort(), ADDRESS_WAIT[wait]);
  try {
    const state = await read(crypto, options, own, late.signal);
    if (!state.ok) {
      const closed =
        state.step === "read" &&
        state.error instanceof ApiProblem &&
        state.error.is("email_unavailable");
      if (!closed) return { address_unread: true };
      const seen = ownSeen(own, await options.store.get("recovery-consent"));
      const last = lastUse(crypto, options, own, seen);
      return last === null || last === "none" ? {} : { address_unread: true };
    }
    const { address, fits, consent: before } = state;
    if (!fits) return { address_unread: true };
    if (address === null) return {};
    // The hub wants a statement for the address it has. For one that no key signed
    // it says as little as it can.
    const next = { text: address.text, wayBack: address.use === "way-back" };
    const signed = signFor(crypto, options, own, { rootKey: newRootKey, before, address: next });
    if ("ok" in signed || signed.salt === null) return { address_unread: true };
    return { email: { consent: signed.consent, salt: signed.salt } };
  } catch {
    // The hub named something that no root key signs for.
    return { address_unread: true };
  } finally {
    clearTimeout(timer);
  }
}
