// Passkeys as a source of one secret each, by the PRF extension of WebAuthn
// (docs/decisions/0016-sign-in.md, section 2). Nothing here signs in: the
// challenge is random, and nobody checks the signature. The secret is what
// opens the account's root key.
//
// Each call shows the system's sheet once, so an app makes it from a press.

import { markNew } from "./newSecret.ts";

/** What the PRF of every passkey is asked for. Another input gives other secrets. */
const PRF_INPUT = new TextEncoder().encode("whitespace/identity/v1/opener");

/** The bytes that a PRF gives. */
const SECRET_BYTES = 32;

export type NewPasskey = {
  /** The account id. A provider keeps one passkey for each account of a host. */
  readonly account: Uint8Array;
  /** What the person's list of passkeys calls it: the handle. */
  readonly name: string;
  /** The credential ids of the account's passkeys. A provider that has one of them makes none. */
  readonly existing: readonly Uint8Array[];
};

/**
 * Why there is no secret.
 *
 * - `unsupported`: this browser or phone has no passkeys, or none with a
 *   secret, as an iPhone before iOS 18.
 * - `dismissed`: the person closed the sheet, waited too long, or has no
 *   passkey that fits. A browser and an iPhone do not say which.
 * - `already_there`: the provider has a passkey of this account.
 * - `no_secret`: the provider keeps the passkey and has no PRF.
 * - `failed`: anything else, such as a page on another host than the
 *   passkeys, or a phone app that the host does not name.
 */
export type PasskeyFailure = {
  readonly ok: false;
  readonly reason: "unsupported" | "dismissed" | "already_there" | "no_secret" | "failed";
};

export type CreatedPasskey = {
  readonly ok: true;
  readonly id: Uint8Array;
  /**
   * `null` if the provider gave none yet. Many give it only when the passkey
   * is used, whatever they say of it now, so `open` it before giving up.
   * An opener made of it gives an entry for the list and opens nothing.
   */
  readonly secret: Uint8Array | null;
};

export type OpenedPasskey = {
  readonly ok: true;
  readonly id: Uint8Array;
  /**
   * The account it was made for, by its own word, or `null` if it does not
   * say. A hint for a sentence on the screen, and no proof of anything.
   */
  readonly account: Uint8Array | null;
  readonly secret: Uint8Array;
};

export interface Passkeys {
  create(passkey: NewPasskey): Promise<CreatedPasskey | PasskeyFailure>;
  /**
   * Lets the person pick one of `ids`, or without them any passkey of the
   * host. An empty list names none, so nothing opens and no sheet shows.
   */
  open(ids?: readonly Uint8Array[]): Promise<OpenedPasskey | PasskeyFailure>;
}

/**
 * The host that passkeys belong to, for good: the one of the web app, from
 * the build's `EXPO_PUBLIC_WEB_APP_URL`, or this machine without it.
 */
export function passkeyHost(webAppUrl: string | undefined): string {
  return webAppUrl ? new URL(webAppUrl).hostname : "localhost";
}

/** The passkeys of `host` in a browser. The page has to stand on that host or below it. */
export function browserPasskeys(host: string): Passkeys {
  return passkeysOf(
    ({ account, name, existing }) =>
      ask(() =>
        navigator.credentials.create({
          publicKey: {
            rp: { id: host, name: "Whitespace" },
            user: { id: bytesOf(account), name, displayName: name },
            challenge: challenge(),
            // Any will do, since nobody checks a signature: ES256, EdDSA, RS256.
            pubKeyCredParams: [-7, -8, -257].map((alg) => ({ type: "public-key", alg })),
            authenticatorSelection: {
              residentKey: "required",
              requireResidentKey: true,
              userVerification: "required",
            },
            excludeCredentials: existing.map(described),
            extensions: { prf: { eval: { first: PRF_INPUT } } },
          },
        }),
      ),
    (ids) =>
      ask(() =>
        navigator.credentials.get({
          publicKey: {
            rpId: host,
            challenge: challenge(),
            userVerification: "required",
            allowCredentials: ids.map(described),
            extensions: { prf: { eval: { first: PRF_INPUT } } },
          },
        }),
      ),
  );
}

/** What a phone answers: an answer, or why there is none. */
type PhoneAnswer = Answer | { readonly reason: PasskeyFailure["reason"] };

/** The app's native module `WhitespacePasskey` (apps/mobile/modules/passkey). */
export type PasskeyModule = {
  create(
    host: string,
    account: Uint8Array,
    name: string,
    existing: readonly Uint8Array[],
    input: Uint8Array,
  ): Promise<PhoneAnswer>;
  open(host: string, ids: readonly Uint8Array[], input: Uint8Array): Promise<PhoneAnswer>;
};

/** The passkeys of `host` in a phone app, which that host has to name in its two `.well-known` files. */
export function nativePasskeys(module: PasskeyModule, host: string): Passkeys {
  const answered = async (answer: Promise<PhoneAnswer>): Promise<Answer | PasskeyFailure> => {
    try {
      const got = await answer;
      return "reason" in got
        ? { ok: false, reason: got.reason }
        : { ...got, secret: secretOf(got.secret) };
    } catch {
      return { ok: false, reason: "failed" };
    }
  };
  return passkeysOf(
    ({ account, name, existing }) =>
      answered(module.create(host, bytesOf(account), name, existing.map(bytesOf), PRF_INPUT)),
    (ids) => answered(module.open(host, ids.map(bytesOf), PRF_INPUT)),
  );
}

type Answer = {
  readonly id: Uint8Array;
  readonly account: Uint8Array | null;
  readonly secret: Uint8Array | null;
};

function passkeysOf(
  create: (passkey: NewPasskey) => Promise<Answer | PasskeyFailure>,
  open: (ids: readonly Uint8Array[]) => Promise<Answer | PasskeyFailure>,
): Passkeys {
  return {
    async create(passkey) {
      const made = await create(passkey);
      if ("reason" in made) return made;
      return { ok: true, id: made.id, secret: made.secret && markNew(made.secret) };
    },
    async open(ids) {
      // A browser takes an empty list for any passkey.
      if (ids?.length === 0) return { ok: false, reason: "dismissed" };
      const used = await open(ids ?? []);
      if ("reason" in used) return used;
      const { id, account, secret } = used;
      return secret === null
        ? { ok: false, reason: "no_secret" }
        : { ok: true, id, account, secret };
    },
  };
}

async function ask(show: () => Promise<Credential | null>): Promise<Answer | PasskeyFailure> {
  if (typeof PublicKeyCredential === "undefined") return { ok: false, reason: "unsupported" };
  try {
    const credential = await show();
    if (!(credential instanceof PublicKeyCredential)) return { ok: false, reason: "failed" };
    const { prf } = credential.getClientExtensionResults();
    const { response } = credential;
    const account = response instanceof AuthenticatorAssertionResponse ? response.userHandle : null;
    return {
      id: new Uint8Array(credential.rawId),
      account: account && new Uint8Array(account),
      secret: secretOf(prf?.results?.first),
    };
  } catch (error) {
    return { ok: false, reason: reasonOf(error) };
  }
}

function reasonOf(error: unknown): PasskeyFailure["reason"] {
  switch (error instanceof DOMException ? error.name : "") {
    case "NotAllowedError":
      return "dismissed";
    case "InvalidStateError":
      return "already_there";
    default:
      return "failed";
  }
}

/** The secret as bytes of its own. Some password managers answer in a form of theirs, which counts as none. */
function secretOf(value: unknown): Uint8Array | null {
  const bytes = ArrayBuffer.isView(value)
    ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice()
    : value instanceof ArrayBuffer
      ? new Uint8Array(value)
      : null;
  return bytes?.length === SECRET_BYTES ? bytes : null;
}

const challenge = () => crypto.getRandomValues(new Uint8Array(32));

/** A copy in a buffer of its own, which the browser's types ask for. */
const bytesOf = (bytes: Uint8Array) => new Uint8Array(bytes);

const described = (id: Uint8Array): PublicKeyCredentialDescriptor => ({
  type: "public-key",
  id: bytesOf(id),
});
