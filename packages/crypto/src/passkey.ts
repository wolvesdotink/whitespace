// Passkeys as a source of one secret each, by the PRF extension of WebAuthn
// (docs/decisions/0016-sign-in.md, section 2). Nothing here signs in: the
// challenge is random, and nobody checks the signature. The secret is what
// opens the account's root key.
//
// Each call shows the system's sheet once, so an app makes it from a press.
// Android can show a small bar in its place, which stays until somebody closes
// it and leaves the page in use. So a page can end the question itself.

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
 *   passkey that fits. A browser and an iPhone do not say which. Also the
 *   answer to a question that the app closed.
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

/** The question of the system for a passkey: one at a time, for the whole app. */
export interface PasskeyQuestion {
  isOpen(): boolean;
  /** Hears when one opens and when it is over. The answer ends it. */
  subscribe(listener: () => void): () => void;
  /**
   * Ends the open question, whose caller hears `dismissed` at once. What the
   * system still answers is dropped, also where it cannot close its sheet.
   */
  close(): void;
}

export interface Passkeys {
  readonly question: PasskeyQuestion;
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
  let ended = new AbortController();
  const ask = (show: (signal: AbortSignal) => Promise<Credential | null>) => {
    ended = new AbortController();
    return answerOf(() => show(ended.signal));
  };
  return passkeysOf(
    ({ account, name, existing }) =>
      ask((signal) =>
        navigator.credentials.create({
          signal,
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
      ask((signal) =>
        navigator.credentials.get({
          signal,
          publicKey: {
            rpId: host,
            challenge: challenge(),
            userVerification: "required",
            allowCredentials: ids.map(described),
            extensions: { prf: { eval: { first: PRF_INPUT } } },
          },
        }),
      ),
    () => ended.abort(),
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
  /** Closes the sheet that is open, and does nothing without one. */
  close(): void;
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
    () => module.close(),
  );
}

type Answer = {
  readonly id: Uint8Array;
  readonly account: Uint8Array | null;
  readonly secret: Uint8Array | null;
};

/**
 * The question of one source of passkeys. `asking` starts one and holds its
 * answer until it is there or `close` was called, and `end` closes the
 * system's sheet. A question that is still open ends first: nobody could
 * close it any more, and its late answer would do what it was asked for.
 */
export function passkeyQuestion(end: () => void) {
  const listeners = new Set<() => void>();
  let close: (() => void) | null = null;
  const set = (next: typeof close) => {
    close = next;
    for (const listener of [...listeners]) listener();
  };
  const question: PasskeyQuestion = {
    isOpen: () => close !== null,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    close: () => close?.(),
  };
  const asking = <T extends object>(start: () => Promise<T>): Promise<T | PasskeyFailure> =>
    new Promise((resolve, reject) => {
      close?.();
      let isOver = false;
      const over = () => {
        isOver = true;
        if (close === mine) set(null);
      };
      const mine = () => {
        over();
        resolve({ ok: false, reason: "dismissed" });
        end();
      };
      start().then(
        (given) => {
          if (isOver) return wipe(given);
          over();
          resolve(given);
        },
        (error: unknown) => {
          if (!isOver) over();
          reject(error);
        },
      );
      set(mine);
    });
  return { question, asking };
}

/** Nobody waits for this answer any more. */
function wipe(answer: object): void {
  if ("secret" in answer && answer.secret instanceof Uint8Array) answer.secret.fill(0);
}

function passkeysOf(
  create: (passkey: NewPasskey) => Promise<Answer | PasskeyFailure>,
  open: (ids: readonly Uint8Array[]) => Promise<Answer | PasskeyFailure>,
  end: () => void,
): Passkeys {
  const { question, asking } = passkeyQuestion(end);
  return {
    question,
    async create(passkey) {
      const made = await asking(() => create(passkey));
      if ("reason" in made) return made;
      return { ok: true, id: made.id, secret: made.secret && markNew(made.secret) };
    },
    async open(ids) {
      // A browser takes an empty list for any passkey.
      if (ids?.length === 0) return { ok: false, reason: "dismissed" };
      const used = await asking(() => open(ids ?? []));
      if ("reason" in used) return used;
      const { id, account, secret } = used;
      return secret === null
        ? { ok: false, reason: "no_secret" }
        : { ok: true, id, account, secret };
    },
  };
}

async function answerOf(show: () => Promise<Credential | null>): Promise<Answer | PasskeyFailure> {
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

/**
 * The secret as bytes of its own, and the ones that came are wiped. Some
 * password managers answer in a form of theirs, which counts as none.
 */
function secretOf(value: unknown): Uint8Array | null {
  const came = ArrayBuffer.isView(value)
    ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
    : value instanceof ArrayBuffer
      ? new Uint8Array(value)
      : null;
  const bytes = came?.length === SECRET_BYTES ? came.slice() : null;
  came?.fill(0);
  return bytes;
}

const challenge = () => crypto.getRandomValues(new Uint8Array(32));

/** A copy in a buffer of its own, which the browser's types ask for. */
const bytesOf = (bytes: Uint8Array) => new Uint8Array(bytes);

const described = (id: Uint8Array): PublicKeyCredentialDescriptor => ({
  type: "public-key",
  id: bytesOf(id),
});
