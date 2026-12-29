// Passkeys that open an account, over the hub's routes for openers (identity
// protocol section 21): signing in with one, giving one to an account whose
// root key this device still holds, the proof that one opens the account,
// after which the device forgets that root key, opening it for one act, and
// taking it back before the last opener goes.

import { type ApiError, ApiProblem, createApiClient } from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordChangedError,
  type CreateAccountOptions,
  checkHubKey,
  checkSlotFree,
  claim,
  dropLeaving,
  type EnrolmentResult,
  enrol,
  forgetProvenRootKey,
  holdRootKey,
  loadRootKey,
  loadRootPublicKey,
  type OpenRootKeyResult,
  openRootKey,
  sameBytes,
  transportOf,
} from "./account.ts";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type OpenedAccount,
  type Opener,
  type OpenerEntry,
  type OpenerInfo,
  type OpenerList,
  type RootKey,
  systemClock,
  type UnixSeconds,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, decoded } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import type { OpenedKeyFile } from "./keyFile.ts";
import { directory, learn, type Own, signedIn, signing } from "./own.ts";
import type { OpenedPasskey } from "./passkey.ts";

/** The hub or the network did not answer what was asked. */
export type NotRead = { readonly ok: false; readonly step: "read"; readonly error: ApiError };

/**
 * What the hub sent does not hold: it lies, another hub answers, or the device
 * clock is wrong. The device stops there, and the app offers no way to go on
 * anyway. `code` is what failed.
 */
export type NotVerified = {
  readonly ok: false;
  readonly step: "unverified";
  readonly code: ErrorCode;
};

export type NotSignedIn = { readonly ok: false; readonly step: "not_signed_in" };

/** This device has no root key any more, so there is nothing it could sign a list with. */
type NoRootKey = { readonly ok: false; readonly step: "no_root_key" };

/** Why a passkey opened no account. The hub learned the hash of its public key. */
export type NotOpened =
  | NotRead
  | NotVerified
  /** No account has this passkey, and the one that it names is not there either. */
  | { readonly ok: false; readonly step: "no_account" }
  /** The account that the passkey names is there, and the passkey does not open it. */
  | { readonly ok: false; readonly step: "closed" };

export interface PasskeyOptions extends CreateAccountOptions {
  /** What `Passkeys.open` or `openKeyFile` gave. The call wipes its secret. */
  readonly passkey: OpenedPasskey | OpenedKeyFile;
}

export type PasskeySignInResult = EnrolmentResult | NotOpened;

/**
 * Signs this device in to the account that a passkey opens (section 21.5): it
 * finds the account by the hash of the passkey's public key, checks all that
 * the hub sent, and only then makes a device key, certifies it and enrols it.
 * Other devices stay as they are.
 *
 * The root key is in memory only until the device key is certified. From
 * there on it is as after `signInWithPhrase`: `resumeAccount` sends an
 * enrolment again whose answer was lost, and `finalizeAccount` ends it.
 *
 * Throws `StoreOccupiedError` if the store holds a record.
 */
export async function signInWithPasskey(
  crypto: WhitespaceCrypto,
  options: PasskeyOptions,
): Promise<PasskeySignInResult> {
  try {
    checkHubKey(crypto, options.hubRootKey);
    await checkSlotFree(options.store);
    const opened = await open(crypto, options);
    if ("ok" in opened) return opened;
    const { account, rootKey } = opened;
    const held = await claim(crypto, options, rootKey, "phrase_only", account).finally(() =>
      rootKey.dispose(),
    );
    const result = await enrol(options, held, true);
    // It is for the list of passkeys alone, so a lost note ends no sign-in.
    if (result.ok) await noteOpened(result.client, opened.opener);
    return result;
  } finally {
    options.passkey.secret.fill(0);
  }
}

/** An opener of the own account. */
export interface OwnOpener extends OpenerInfo {
  /** Whether a device ever told the hub that it opened the account. */
  readonly opened: boolean;
  /** When the hub took it, in days since 1 January 1970, or `null` if it does not say. */
  readonly takenOn: number | null;
  /** The key id in hex of the device that sent it, by the hub's word, or `null`. */
  readonly takenBy: string | null;
}

/**
 * A device of the account asks for a passkey of its own (section 21.6). This
 * device verified that the device signed it, and that it is for the current
 * root key. The name in `opener` is what whoever asks chose.
 */
export interface OpenerRequest {
  /** The key id in hex of the device that asks. It can be this one. */
  readonly device: string;
  /** When the hub recorded that device, by its signed answer. */
  readonly recordedAt: UnixSeconds;
  readonly opener: OpenerInfo;
  /** The signed request itself. */
  readonly request: string;
}

/** The hub's list of the account's openers. */
export interface OwnOpeners {
  readonly openers: readonly OwnOpener[];
  /** The signed list itself, or `null` before the first one. `signPasskey` takes it. */
  readonly list: string | null;
  /** Whether this device holds the root key, with which it can sign another list. */
  readonly holdsRootKey: boolean;
  /**
   * The keys of the backups from before the last root key change, sealed for
   * the root key, or `null` once every backup is sealed anew (section 21.8).
   */
  readonly earlierBackups: string | null;
}

/** A request as the hub hands it out, which nobody verified. */
type Asked = Pick<OpenerRequest, "device" | "request">;

/**
 * Reads the openers of the account, verified with the root key that this
 * device pinned. The store keeps the newest list that the device has seen: an
 * older one, or none, is an answer that does not hold. `requests` leaves out
 * those that do not verify or whose device the directory did not show.
 */
export async function readOpeners(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<
  | ({ readonly ok: true; readonly requests: readonly OpenerRequest[] } & OwnOpeners)
  | NotSignedIn
  | NotRead
  | NotVerified
> {
  return signedIn(crypto, options, async (own) => {
    const read = await listOpeners(crypto, options, own);
    if (!read.ok) return read;
    const verified = await verifyRequests(crypto, options, own, read.requests);
    const requests = verified.flatMap(({ asked, answer }) => {
      if ("ok" in answer) return [];
      const { entry, recordedAt } = answer;
      const opener = entry.info;
      entry.dispose();
      return [{ ...asked, recordedAt, opener }];
    });
    return { ...read, requests };
  });
}

/** A request that holds, whose entry the caller disposes, or why it does not. */
type CheckedRequest =
  | { readonly entry: OpenerEntry; readonly recordedAt: UnixSeconds }
  | NotRead
  | NotVerified;

/**
 * What each of `requests` asks for, checked with what the directory says of its
 * device now and with what this device learned before: a device that it saw
 * revoked asks for nothing, whatever the hub answers today.
 */
async function verifyRequests(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  { session: { account }, rootPublic }: Own,
  requests: readonly Asked[],
): Promise<readonly { readonly asked: Asked; readonly answer: CheckedRequest }[]> {
  if (requests.length === 0) return [];
  const hub = directory(options);
  const [keys, standings] = await Promise.all([
    hub.get("/directory/hub-keys"),
    Promise.all(
      requests.map(async ({ device, request }) => ({
        asked: { device, request },
        standing: await hub.get("/directory/key-standings/{key_id}", { path: { key_id: device } }),
      })),
    ),
  ]);
  return learn(crypto, options, (viewer) =>
    standings.map(({ asked, standing }) => {
      if (!keys.ok) return { asked, answer: notRead(keys.error) };
      if (!standing.ok) return { asked, answer: notRead(standing.error) };
      try {
        addCertificates(viewer, keys.data.certificates);
        if (viewer.pinnedRootKey(account) === null) viewer.pinOwnRootKey(account, rootPublic);
        const says = fromBase64(standing.data.answer);
        const recordedAt = viewer.verifyStanding(account, fromHex(asked.device), says);
        if (recordedAt === null) return { asked, answer: notVerified("wrong_signer") };
        const entry = viewer.verifyOpenerRequest(account, says, fromBase64(asked.request));
        return { asked, answer: { entry, recordedAt } };
      } catch (error: unknown) {
        return { asked, answer: failed(error) };
      }
    }),
  );
}

/** `readOpeners`, for the device of `own`, with the requests as the hub gave them. */
export async function listOpeners(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<
  ({ readonly ok: true; readonly requests: readonly Asked[] } & OwnOpeners) | NotRead | NotVerified
> {
  for (;;) {
    const newest = await options.store.get("openers");
    const answer = await signing(options, own.session).get("/identity/openers");
    if (!answer.ok) return notRead(answer.error);
    const { openers: list = null, notes, requests } = answer.data;
    const { earlier_backups: earlierBackups = null } = answer.data;
    const verified = await keepList(crypto, options, own, list, newest);
    // Another tab saw a list meanwhile, which this answer may be older than.
    if (verified === null) continue;
    if ("ok" in verified) return verified;
    const noted = new Map(notes.map((note) => [note.opener, note]));
    const openers = verified.openers.map((one) => {
      const note = noted.get(toHex(one.id));
      return {
        ...one,
        opened: typeof note?.first_opened_on === "number",
        takenOn: note?.taken_on ?? null,
        takenBy: note?.taken_by ?? null,
      };
    });
    verified.dispose();
    const holdsRootKey = own.info.rootKey === "held";
    return { ok: true, openers, list, holdsRootKey, earlierBackups, requests };
  }
}

/** What `stored` holds of the account of `own`, without the account id before it. */
export function ownSeen({ session: { account } }: Own, stored: Uint8Array | null) {
  return stored !== null && sameBytes(stored.subarray(0, account.length), account)
    ? stored.slice(account.length)
    : null;
}

/**
 * Verifies `signed`, which the root key said of the account, against `newest`,
 * which the store held under `name`, and stores it in its place: the account
 * id, then the envelope. `null` if the store holds another one by now.
 *
 * A tab that read its account before a root key change goes on with the old
 * root key. Its statement must not take the place of a newer one, or this
 * device would then take an older one of the new root key, such as a list with
 * openers that the person removed. One of the new root key is only ever stored
 * after the account record has that key, and the caller read `newest` before
 * this reads the record. So either the record says that the key is gone, or a
 * later statement lets the write below fail.
 */
export async function keepNewest<T extends { dispose(): void }>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  name: "openers" | "recovery-consent",
  signed: string | null,
  newest: Uint8Array | null,
  verify: (seen: Uint8Array | null) => T | NotVerified,
): Promise<T | NotVerified | null> {
  const { account } = own.session;
  const current = await loadRootPublicKey(crypto, options.store);
  if (current === null || !sameBytes(current, own.rootPublic)) {
    return notVerified("root_key_changed");
  }
  const seen = ownSeen(own, newest);
  const verified = verify(seen);
  if (signed === null || "ok" in verified) return verified;
  const envelope = fromBase64(signed);
  if (seen !== null && sameBytes(seen, envelope)) return verified;
  const next = new Uint8Array(account.length + envelope.length);
  next.set(account);
  next.set(envelope, account.length);
  try {
    if (await options.store.replace(name, newest, next)) return verified;
  } catch (error: unknown) {
    verified.dispose();
    throw error;
  }
  verified.dispose();
  return null;
}

/** `keepNewest` for a list of openers. */
const keepList = (
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  list: string | null,
  newest: Uint8Array | null,
) =>
  keepNewest(crypto, options, own, "openers", list, newest, (seen) =>
    // A root key change brings a list too, so an account that had one has one.
    list === null && seen !== null
      ? notVerified("broken_chain")
      : verifiedOpeners(crypto, options, own, list, seen),
  );

/** A signed list, as the hub takes it. It holds no secret. */
export interface NewOpeners {
  readonly openers: string;
  readonly shares: readonly string[];
}

/** A passkey that no list has yet. */
export interface PasskeyToAdd {
  /**
   * What `Passkeys.create` gave, with the secret of `Passkeys.open` where the
   * creation gave none, and the account it was made for. A key file has no
   * id, and its secret is what `openKeyFile` read. The call wipes the secret.
   */
  readonly passkey: {
    readonly id: Uint8Array | null;
    readonly account: Uint8Array;
    readonly secret: Uint8Array;
  };
  /** What the list of passkeys calls it, 1 to 64 bytes. */
  readonly name: string;
}

export interface SignPasskeyOptions extends CreateAccountOptions, PasskeyToAdd {
  /** The list that comes before, from `readOpeners`. The person has seen it. */
  readonly before: string | null;
  /** The openers that go, by id in hex: those that this passkey takes the place of. */
  readonly replaces: readonly string[];
}

export type SignedOpeners =
  | {
      readonly ok: true;
      readonly list: NewOpeners;
      /** Who opens the account once the hub has the list. */
      readonly openers: readonly OpenerInfo[];
    }
  | NotSignedIn
  | NotVerified;

/**
 * Signs the list that gives the account a passkey, with the root key that this
 * device holds. It asks the hub nothing, so a lost connection costs nobody the
 * touch. `sendOpeners` sends the list, and after a lost answer the same one
 * again: a second one signed for the same place in the chain is another list,
 * which the hub refuses.
 */
export async function signPasskey(
  crypto: WhitespaceCrypto,
  options: SignPasskeyOptions,
): Promise<SignedOpeners | NoRootKey> {
  try {
    return await holding(crypto, options, async (own, rootKey) => {
      const { before, replaces: remove } = options;
      return signWith(crypto, options, own, { rootKey, before, add: options, remove });
    });
  } finally {
    options.passkey.secret.fill(0);
  }
}

/** The passkey that opened the root key for the change is one of those that go. */
export type OpenerEnds = { readonly ok: false; readonly step: "opener_ends" };

export interface OpenersChange {
  /** The account's root key, opened for this change. The caller disposes it. */
  readonly rootKey: RootKey;
  /** The `opener` that `openRootKeyFrom` gave with `rootKey`. */
  readonly openedBy: string | null;
  /** The list that comes before, from `readOpeners`. The person has seen it. */
  readonly before: string | null;
  /** A new passkey, or the one that a device asks for and the person agreed to. */
  readonly add: PasskeyToAdd | OpenerRequest | null;
  /** The ids in hex of the openers that go. `openedBy` must stay, or nothing shows that anything opens the account. */
  readonly remove: readonly string[];
}

/**
 * `signPasskey`, on a device that holds no root key, for removing openers, and
 * for one that a device asks for: then the directory has to say once more that
 * the device acts for the account.
 */
export async function signOpeners(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & OpenersChange,
): Promise<SignedOpeners | OpenerEnds | NotRead> {
  const { add, openedBy, ...change } = options;
  try {
    if (openedBy !== null && change.remove.includes(openedBy)) {
      return { ok: false, step: "opener_ends" };
    }
    return await signedIn(crypto, options, async (own) => {
      if (add === null || "passkey" in add) {
        return signWith(crypto, options, own, { ...change, add });
      }
      const [checked] = await verifyRequests(crypto, options, own, [add]);
      if (checked === undefined) throw new Error("no answer about the request");
      if ("ok" in checked.answer) return checked.answer;
      return signList(crypto, options, own, change, checked.answer.entry);
    });
  } finally {
    if (add !== null && "passkey" in add) add.passkey.secret.fill(0);
  }
}

/** `signList`, with a passkey of this device. */
function signWith(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  {
    add,
    ...change
  }: Omit<OpenersChange, "openedBy" | "add"> & { readonly add: PasskeyToAdd | null },
): SignedOpeners {
  const entry = add && entryOf(crypto, options, own, add);
  return entry !== null && "ok" in entry ? entry : signList(crypto, options, own, change, entry);
}

/** The entry of a new passkey. The caller disposes it. */
function entryOf(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  { session, rootPublic }: Own,
  { passkey, name }: PasskeyToAdd,
): OpenerEntry | NotSignedIn {
  // Another tab can put another account here while the sheet is open.
  if (!sameBytes(passkey.account, session.account)) return { ok: false, step: "not_signed_in" };
  const opener = openerOf(crypto, passkey.secret);
  try {
    return opener.entry({
      account: session.account,
      hubRootKey: options.hubRootKey,
      rootKey: rootPublic,
      credentialId: passkey.id,
      name,
      madeAt: (options.clock ?? systemClock)(),
    });
  } finally {
    opener.dispose();
  }
}

/** Signs the list after `before`. It disposes `entry`. */
function signList(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  { rootKey, before: list, remove }: Omit<OpenersChange, "openedBy" | "add">,
  entry: OpenerEntry | null,
): SignedOpeners {
  const before = verifiedOpeners(crypto, options, own, list);
  if ("ok" in before) {
    entry?.dispose();
    return before;
  }
  try {
    const signedAt = (options.clock ?? systemClock)();
    const keep = before.openers.map(({ id }) => id).filter((id) => !remove.includes(toHex(id)));
    const { envelope, shares } = rootKey.signOpeners({ before, keep, add: entry, signedAt });
    const signed = {
      openers: toBase64Url(envelope),
      shares: shares.map(({ share }) => toBase64Url(share)),
    };
    const after = verifiedOpeners(crypto, options, own, signed.openers);
    if ("ok" in after) return after;
    const { openers } = after;
    after.dispose();
    return { ok: true, list: signed, openers };
  } finally {
    entry?.dispose();
    before.dispose();
  }
}

/**
 * Asks the other devices of the account to put a passkey of this one on the
 * list, for a person who has nothing here that opens the account. The hub
 * keeps the last request of each device for 7 days. After a lost answer ask
 * again with the same passkey.
 */
export async function requestPasskey(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & PasskeyToAdd,
): Promise<{ readonly ok: true } | NotSignedIn | NotRead> {
  try {
    return await signedIn(crypto, options, async (own) => {
      const entry = entryOf(crypto, options, own, options);
      if ("ok" in entry) return entry;
      let request: Uint8Array;
      try {
        request = own.session.requestOpener(entry, (options.clock ?? systemClock)());
      } finally {
        entry.dispose();
      }
      const body = { request: toBase64Url(request) };
      const sent = await signing(options, own.session).put("/identity/opener-request", { body });
      return sent.ok ? { ok: true } : notRead(sent.error);
    });
  } finally {
    options.passkey.secret.fill(0);
  }
}

/**
 * Ends the request of `device`: the person said no, or this device takes back
 * its own. A device that is new ends no other's (`device_too_new`).
 */
export async function endPasskeyRequest(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & { readonly device: string },
): Promise<{ readonly ok: true } | NotSignedIn | NotRead> {
  return signedIn(crypto, options, async (own) => {
    const path = { device: options.device };
    const hub = signing(options, own.session);
    const ended = await hub.delete("/identity/opener-requests/{device}", { path });
    return ended.ok ? { ok: true } : notRead(ended.error);
  });
}

/**
 * Sends a list that `signPasskey` or `signOpeners` signed. The hub takes the one it has as often
 * as it comes, and from then on this device takes no older one from it.
 */
export async function sendOpeners(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & { readonly list: NewOpeners },
): Promise<{ readonly ok: true } | NotSignedIn | NotRead> {
  return signedIn(crypto, options, async (own) => {
    const { openers, shares } = options.list;
    const body = { openers, shares: [...shares] };
    const sent = await signing(options, own.session).put("/identity/openers", { body });
    if (!sent.ok) return notRead(sent.error);
    let kept: OpenerList | NotVerified | null = null;
    while (kept === null) {
      const newest = await options.store.get("openers");
      kept = await keepList(crypto, options, own, openers, newest);
    }
    // If it is not verified, another tab has seen a newer one, or changed the root key.
    if (!("ok" in kept)) kept.dispose();
    return { ok: true };
  });
}

export interface LastOpenerRemoval extends CreateAccountOptions {
  /** The account's root key, which the opener opened for this. The caller disposes it. */
  readonly rootKey: RootKey;
  /** The list that comes before, from `readOpeners`. The person has seen it. */
  readonly before: string;
  /** The ids in hex of the openers that go. */
  readonly remove: readonly string[];
}

/**
 * Takes the last opener that opens the account off the list, for an account
 * that has another way back. The device takes the root key back first: one
 * write puts the key and the signed list into the account record, and only then
 * the list goes to the hub. So whenever the app ends, the device or the opener
 * opens the account. Whether the account may be without an opener, the caller
 * asks.
 *
 * The list stays in the record until the hub took it or refused it for what it
 * is. Until then nothing makes the device forget the root key, and the app calls
 * `resumeLastOpener` at its next start. After a refusal the opener is still on
 * the list, and `provePasskey` makes the device forget the root key again.
 *
 * `replacing` says that a root key change waits, and nothing was stored. Throws
 * `AccountRecordChangedError` if another tab was first, and then nothing was sent.
 */
export async function removeLastOpener(
  crypto: WhitespaceCrypto,
  options: LastOpenerRemoval,
): Promise<
  | { readonly ok: true }
  | { readonly ok: false; readonly step: "replacing" }
  | NotSignedIn
  | NotVerified
  | NotRead
> {
  return signedIn(crypto, options, async (own) => {
    if (own.replacement !== null) return { ok: false, step: "replacing" };
    const { rootKey, before, remove } = options;
    const signed = signWith(crypto, options, own, { rootKey, before, add: null, remove });
    if (!signed.ok) return signed;
    const leaving = signed.list.openers;
    await holdRootKey(crypto, options.store, own.info, rootKey, leaving);
    return sendLeaving(crypto, options, own.info, leaving);
  });
}

/** Sends the list that `removeLastOpener` stored once more. `null` if none waits. */
export async function resumeLastOpener(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<{ readonly ok: true } | NotSignedIn | NotRead | null> {
  return signedIn(crypto, options, async ({ info, leaving }) =>
    leaving === null ? null : sendLeaving(crypto, options, info, leaving),
  );
}

async function sendLeaving(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  record: AccountRecord,
  leaving: string,
): Promise<{ readonly ok: true } | NotSignedIn | NotRead> {
  // Nobody new is on the list, so no copy of the root key goes with it.
  const sent = await sendOpeners(crypto, { ...options, list: { openers: leaving, shares: [] } });
  const isOver = sent.ok || (sent.step === "read" && isRefusal(sent.error));
  if (isOver) await dropLeaving(options.store, record, leaving);
  return sent;
}

/** Whether the hub refused what was asked, and not only this one request for it. */
const isRefusal = (error: ApiError): boolean =>
  error instanceof ApiProblem &&
  error.status >= 400 &&
  error.status < 500 &&
  ![401, 408, 425, 429].includes(error.status);

/** Why a passkey did not open the account that is signed in here. */
export type NotOwn =
  | NotSignedIn
  | NotRead
  | NotVerified
  /** The passkey is one of this account, and does not open it. */
  | { readonly ok: false; readonly step: "closed" }
  /** The passkey is one of another account. */
  | { readonly ok: false; readonly step: "other_account" };

/**
 * What opens the account's root key for one act: the recovery phrase as the
 * person typed it, or what `Passkeys.open` or `openKeyFile` just gave. The
 * call that takes a passkey or a key file wipes its secret.
 */
export type KeyFrom = string | OpenedPasskey | OpenedKeyFile;

/** The root key, and the id in hex of the opener that opened it, or `null` for the phrase. */
export type OpenedRootKey = {
  readonly ok: true;
  readonly rootKey: RootKey;
  readonly opener: string | null;
};

/**
 * Opens the root key of the signed-in account for one statement, such as the
 * block of a device. The caller signs it and disposes the key. Nothing is
 * stored. A passkey opens it from what the hub answers now, and the key has to
 * be the one that this device pinned.
 */
export async function openRootKeyFrom(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  from: KeyFrom,
): Promise<OpenedRootKey | Exclude<OpenRootKeyResult, { readonly ok: true }> | NotOwn> {
  if (typeof from === "string") {
    const opened = await openRootKey(crypto, options.store, from);
    return opened.ok ? { ...opened, opener: null } : opened;
  }
  try {
    return await signedIn(crypto, options, async (own) => {
      const opened = await openOwn(crypto, { ...options, passkey: from }, own);
      if ("step" in opened) return opened;
      // It is for the list of passkeys alone, so a lost note ends no act.
      await noteOpened(signing(options, own.session), opened.opener);
      return { ok: true, rootKey: opened.rootKey, opener: opened.opener };
    });
  } finally {
    from.secret.fill(0);
  }
}

export type ProofResult =
  /** The passkey opens the account, and this device has no root key any more. */
  { readonly ok: true; readonly record: AccountRecord } | NoRootKey | NotOwn;

/**
 * Proves that a passkey opens the account, and then deletes the root key from
 * this device, for which the passkey is the way to it from then on.
 *
 * The proof is a sign-in up to the enrolment, from what the hub answers now
 * and not from anything this device kept. It has to end at the root key that
 * the device holds, and the hub has to confirm that the list it was checked
 * against is the account's. If anything fails, the root key stays. Throws
 * `AccountRecordChangedError` if another write of the record came between, or if
 * a list of `removeLastOpener` still waits.
 */
export async function provePasskey(
  crypto: WhitespaceCrypto,
  options: PasskeyOptions,
): Promise<ProofResult> {
  try {
    return await signedIn(crypto, options, async (own) => {
      // The passkey opens the key, so the copy on this device stays closed.
      if (own.info.rootKey !== "held") return { ok: false, step: "no_root_key" };
      const opened = await openOwn(crypto, options, own);
      if ("step" in opened) return opened;
      opened.rootKey.dispose();
      const read = await listOpeners(crypto, options, own);
      if (!read.ok) return read;
      if (read.list !== opened.listed) return notVerified("broken_chain");
      const noted = await noteOpened(signing(options, own.session), opened.opener);
      if (!noted.ok) return notRead(noted.error);

      const record = await forgetProvenRootKey(crypto, options.store, own.info);
      if (record === null || record === "removed") throw new AccountRecordChangedError();
      return { ok: true, record };
    });
  } finally {
    options.passkey.secret.fill(0);
  }
}

export const notRead = (error: ApiError): NotRead => ({ ok: false, step: "read", error });
export const notVerified = (code: ErrorCode): NotVerified => ({
  ok: false,
  step: "unverified",
  code,
});

/** The code of a check that failed. Bytes that do not decode throw no `CryptoError`. */
export const failed = (error: unknown): NotVerified =>
  notVerified(error instanceof CryptoError ? error.code : "malformed");

export function openerOf(crypto: WhitespaceCrypto, secret: Uint8Array): Opener {
  try {
    return crypto.opener(secret);
  } finally {
    secret.fill(0);
  }
}

const noteOpened = (hub: ReturnType<typeof signing>, opener: string) =>
  hub.put("/identity/openers/opened", { body: { opener } });

/** Runs `run` with the keys of the signed-in device while it holds the root key. */
function holding<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  run: (own: Own, rootKey: RootKey) => Promise<T>,
): Promise<T | NotSignedIn | NoRootKey> {
  return signedIn(crypto, options, async (own) => {
    const rootKey = await loadRootKey(crypto, options.store);
    if (rootKey === null) return { ok: false, step: "no_root_key" };
    try {
      return await run(own, rootKey);
    } finally {
      rootKey.dispose();
    }
  });
}

/** The verified `list` of the own account, or the empty one that comes before the first. */
export function verifiedOpeners(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  { session, rootPublic }: Own,
  list: string | null,
  newest: Uint8Array | null = null,
): OpenerList | NotVerified {
  if (list === null) return crypto.noOpeners(session.account, options.hubRootKey);
  const viewer = crypto.createViewerState(options.hubRootKey, options.clock);
  try {
    viewer.pinOwnRootKey(session.account, rootPublic);
    return viewer.verifyOpeners(session.account, fromBase64(list), newest);
  } catch (error: unknown) {
    return failed(error);
  } finally {
    viewer.dispose();
  }
}

/** What a passkey opened, the hub's list as it came, and the id of the opener in hex. */
type Opened = OpenedAccount & { readonly listed: string; readonly opener: string };

/** `open`, where it has to end at the account and the root key of this device. A caller that needs the opener afterwards gives it. */
export async function openOwn(
  crypto: WhitespaceCrypto,
  options: PasskeyOptions,
  own: Own,
  opener?: Opener,
): Promise<Omit<Opened, "account" | "openers"> | Exclude<NotOwn, NotSignedIn>> {
  const { account } = own.session;
  const opened = await (opener ? openWith(crypto, options, opener) : open(crypto, options));
  if ("step" in opened) {
    if (opened.step !== "no_account" && opened.step !== "closed") return opened;
    const named = options.passkey.account ?? account;
    return { ok: false, step: sameBytes(named, account) ? "closed" : "other_account" };
  }
  const { rootKey } = opened;
  const isOwn = sameBytes(opened.account, account);
  if (isOwn && sameBytes(rootKey.verifyingKey, own.rootPublic)) return opened;
  rootKey.dispose();
  return isOwn ? notVerified("root_key_changed") : { ok: false, step: "other_account" };
}

/** What the hub has for the passkey, opened and checked. Its secret and its key are gone after that. */
async function open(
  crypto: WhitespaceCrypto,
  options: PasskeyOptions,
): Promise<Opened | NotOpened> {
  const opener = openerOf(crypto, options.passkey.secret);
  try {
    return await openWith(crypto, options, opener);
  } finally {
    opener.dispose();
  }
}

async function openWith(
  crypto: WhitespaceCrypto,
  options: PasskeyOptions,
  opener: Opener,
): Promise<Opened | NotOpened> {
  const hub = createApiClient({ baseUrl: options.baseUrl, ...transportOf(options) });
  // A browser can keep an answer from before a new root key for 12 hours.
  const cache = "reload";
  const rootKeyOf = (account: string) =>
    hub.get("/directory/accounts/{account}/root-key", { path: { account }, cache });

  const found = await hub.post("/identity/opener-lookups", { body: { opener: toHex(opener.id) } });
  if (!found.ok) {
    if (!isProblem(found.error, "opener_not_found")) return notRead(found.error);
    const { account } = options.passkey;
    if (account === null) return { ok: false, step: "no_account" };
    const there = await rootKeyOf(toHex(account));
    if (there.ok) return { ok: false, step: "closed" };
    return isProblem(there.error, "unknown_account", "malformed")
      ? { ok: false, step: "no_account" }
      : notRead(there.error);
  }
  const keys = await hub.get("/directory/hub-keys", { cache });
  if (!keys.ok) return notRead(keys.error);
  const served = await rootKeyOf(found.data.account);
  if (!served.ok) return notRead(served.error);

  const viewer = crypto.createViewerState(options.hubRootKey, options.clock);
  try {
    addCertificates(viewer, keys.data.certificates);
    const opened = viewer.signIn({
      opener,
      share: fromBase64(found.data.share),
      openers: fromBase64(found.data.openers),
      ...decoded(served.data),
    });
    opened.openers.dispose();
    return { ...opened, listed: found.data.openers, opener: toHex(opener.id) };
  } catch (error: unknown) {
    return failed(error);
  } finally {
    viewer.dispose();
  }
}

const isProblem = (error: ApiError, ...codes: string[]): boolean =>
  error instanceof ApiProblem && codes.some((code) => error.is(code));
