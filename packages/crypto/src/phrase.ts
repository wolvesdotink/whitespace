// A new root key for the account, with a new recovery phrase or for its
// passkeys alone, and blocking a device, on a signed-in device: identity
// protocol sections 6.5, 9.6, 9.7 and 21.4.

import { type ApiClient, type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import {
  AccountRecordChangedError,
  type CreateAccountOptions,
  keyIdOf,
  reencode,
  rewrite,
  rootPublicOf,
  type StoredReplacement,
  sameBytes,
} from "./account.ts";
import { addressForChange } from "./address.ts";
import {
  type BackupsLeft,
  backupKeysOf,
  backupsLeft,
  dropEarlierKeys,
  sealBackupsAnew,
} from "./backupPhrase.ts";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type Opener,
  type OpenerEntry,
  type PhraseFault,
  RootKey,
  type Session,
  systemClock,
  type UnixSeconds,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import {
  addCertificates,
  endedByWayBack,
  keyHash,
  pinServedRootKey,
  type ServedRootKey,
  servedRecovery,
} from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import {
  type KeyFrom,
  listOpeners,
  type NotOwn,
  type NotVerified,
  type OwnOpener,
  type OwnOpeners,
  openerOf,
  openOwn,
  type PasskeyToAdd,
  verifiedOpeners,
} from "./openers.ts";
import { directory, learn, type Own, signedIn, signing, storedViewer } from "./own.ts";
import { forgetWayBack } from "./wayBackStore.ts";

/** A device key of the account in the hub's list, which the hub does not sign. */
export type ListedDevice = components["schemas"]["ListedDevice"];

/** The account's root key was replaced, and not by a change of this device. */
type ReplacedElsewhere = { readonly ok: false; readonly step: "replaced_elsewhere" };

/** Why the phrase cannot be replaced now. Nothing was signed. */
export type NotReady =
  /** The store holds no `finalized` record. */
  | { readonly ok: false; readonly step: "not_signed_in" }
  /** The hub did not answer one of the reads. */
  | { readonly ok: false; readonly step: "read"; readonly error: ApiError }
  /** What the hub's directory answered does not verify. `code` is what failed. */
  | { readonly ok: false; readonly step: "unverified"; readonly code: ErrorCode }
  | ReplacedElsewhere
  /** This device signed in too recently. From `until` on it can. */
  | { readonly ok: false; readonly step: "too_new"; readonly until: number }
  /** The account has had as many root keys as it can. */
  | { readonly ok: false; readonly step: "too_many_changes" };

export type PreparationResult =
  /** Every device key that acts or acted since the last change, this device's too. */
  | {
      readonly ok: true;
      readonly devices: readonly ListedDevice[];
      readonly openers: readonly OwnOpener[];
    }
  | NotReady
  /** The change this device sent earlier was recorded: the new root key holds. */
  | {
      readonly ok: false;
      readonly step: "replaced_here";
      readonly at: number | null;
      readonly only_openers: boolean;
      readonly address_unread?: true;
    };

export interface ReplaceRootKeyOptions extends CreateAccountOptions {
  /** What opens the root key that goes, or that key itself where the device holds it. The call disposes it. */
  readonly from: KeyFrom | RootKey;
  /**
   * The phrase that takes over: of a new `RootKey`, once the person
   * confirmed that they wrote it down. While the record is `replacing`, the
   * same one again, typed from their paper. `null` for a root key that nobody
   * sees: then `add`, or without it `from`, is a passkey or a key file that
   * opens the new root key before anything is stored or sent.
   */
  readonly newPhrase: string | null;
  /**
   * A new passkey or key file that comes with a root key that nobody sees. It
   * is the way to an opener for a device that is paused, whose lists the hub
   * refuses, and with it `from` need not stay. The secret is the one of
   * `Passkeys.open` or `openKeyFile`: what came with the creation of a passkey
   * shows nothing. The call wipes it.
   */
  readonly add?: PasskeyToAdd;
  /**
   * The other devices that stay signed in, as `prepareReplacement` gave them
   * and the person saw them. Every other device ends.
   */
  readonly keep: readonly ListedDevice[];
  /** The ids in hex of the openers that stay, as the person saw them. Every other one ends. */
  readonly keepOpeners: readonly string[];
  /**
   * Goes on after `earlier_backups_closed`. The person knows by then that
   * backups from before the last root key change may be lost.
   */
  readonly loseEarlierBackups?: boolean;
}

/** What became of the stored change after it was sent. */
export type ReplacementResult =
  /**
   * The new root key holds, and a phrase of the old one can be destroyed. `at` is when the
   * recorded change was signed, one of `OwnReplacements.kept`, or `null` if
   * another tab finished it and this one did not read it in the directory.
   * `backups` is what the new phrase does not open of the messages, or `null`
   * if the hub did not say. While some are `behind`, the old phrase opens them
   * too, and `resealBackups` ends that. With `only_openers` there is no new
   * phrase. With `address_unread` nobody could read the email address, if
   * there is one: it gets notices alone until the new root key signs for it.
   */
  | {
      readonly ok: true;
      readonly at: number | null;
      readonly backups: BackupsLeft | null;
      readonly only_openers: boolean;
      readonly address_unread?: true;
    }
  /**
   * The hub's directory does not show the change yet, and either phrase can
   * hold: the person keeps both papers. `resumeReplacement` sends it again.
   * `error` is what the hub or the network answered, or `null` if the hub
   * took the change. A refusal is not signed, so it decides nothing: after
   * `revoked`, call `replaceRootKey` again with the two phrases, or with a
   * passkey that the change keeps.
   */
  | {
      readonly ok: false;
      readonly step: "waiting";
      readonly error: ApiError | null;
      readonly only_openers: boolean;
    }
  /** The hub can no longer record the change. The old root key still holds. */
  | { readonly ok: false; readonly step: "expired"; readonly only_openers: boolean }
  | ReplacedElsewhere;

export type ReplaceRootKeyResult =
  | ReplacementResult
  | NotReady
  | Exclude<NotOwn, { readonly step: "read" | "unverified" | "not_signed_in" }>
  /** The passkey is not one of those that stay, and none is new, so nothing shows that one of them opens the account. */
  | { readonly ok: false; readonly step: "opener_ends" }
  /** What `add` holds is on the list already, so it is nothing new: whoever took it has the new root key too. */
  | { readonly ok: false; readonly step: "opener_known" }
  /** The change that waits is not sealed to `add`, or without it to `from`. Only what it is sealed to goes on. */
  | { readonly ok: false; readonly step: "not_chosen" }
  /** The change that waits brings a new opener, and this call has no `add`. That one would be lost unseen. */
  | { readonly ok: false; readonly step: "opener_left_out" }
  /** The text is no recovery phrase. */
  | {
      readonly ok: false;
      readonly step: "phrase";
      readonly which: "old" | "new";
      readonly fault: PhraseFault;
    }
  /**
   * `old`: the phrase is not this account's. `new`: it is the old one, or
   * not the one of the change that this device stored.
   */
  | { readonly ok: false; readonly step: "other_root_key"; readonly which: "old" | "new" }
  /** The hub says that the new phrase opens an account already. The person needs another one. */
  | { readonly ok: false; readonly step: "new_phrase_used" }
  /** The devices or the openers are not those that the person saw. */
  | { readonly ok: false; readonly step: "list_mismatch" }
  /**
   * What the hub keeps of the backup keys of earlier root keys does not open.
   * Backups that are not sealed anew yet may be lost with this change, and
   * only `loseEarlierBackups` goes on.
   */
  | { readonly ok: false; readonly step: "earlier_backups_closed" };

/** After this many seconds the hub cannot record a change any more (section 6.5, step 7). */
const changeLifetime = 86_700;
/** The hub leaves the other 8 of 32 for the way back by mail (section 9.6). */
const maxChanges = 24;
const maxListed = 1024;

/** What the directory says of the account, verified from its pinned root key. */
interface Seen {
  readonly current: Uint8Array;
  readonly changes: readonly Uint8Array[];
  /** When the changes that list this device as going on, or as ended, were signed. */
  readonly kept: readonly UnixSeconds[];
  readonly ended: readonly UnixSeconds[];
  readonly answeredAt: UnixSeconds;
}

/** The account came back by mail with a root key that this device does not take. */
interface Recovered {
  readonly ok: false;
  readonly step: "unverified";
  readonly code: "root_key_recovered";
  readonly known: OwnReplacements;
  readonly served: {
    readonly certificates: readonly string[];
    readonly rootKey: ServedRootKey;
  };
}

/**
 * Reads what a person needs to see before they replace the phrase: steps 1
 * and 3 of section 6.5. It signs and changes nothing, except that it takes
 * over a root key that the directory shows as the account's new one.
 */
export async function prepareReplacement(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<PreparationResult> {
  return signedIn(crypto, options, async (own) => {
    const ready = await prepare(crypto, options, own);
    if (!ready.ok) return ready;
    const { devices, openers } = ready;
    return { ok: true, devices, openers: openers.openers };
  });
}

/** What the root key changes of the account say of this device. */
export interface OwnReplacements {
  readonly ok: true;
  /** How many changes there are. */
  readonly changes: number;
  /** When each change was signed that kept this device, oldest first. */
  readonly kept: readonly number[];
  /** When the change was signed that signed this device out, or `null`. */
  readonly endedAt: number | null;
  /**
   * When the account came back by mail with a root key that this device does
   * not know, in the words of whoever did it, or `null`. That signed out every
   * device, and this one never takes over the new root key: whoever reads the
   * person's mail can have made it (section 23).
   */
  readonly recoveredAt: number | null;
  /**
   * That way back itself signed this device out, as the hub's signed answer
   * says. Missing if something else did before, such as a block by another
   * device, and as long as nobody knows.
   */
  readonly endedByWayBack?: true;
}

/**
 * Reads whether the phrase was replaced since this device signed in: the
 * notices of section 6.5. A device that stays signed in takes over the new
 * root key. While a change of its own is stored, `resumeReplacement` does.
 */
export async function readReplacements(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<OwnReplacements | Extract<NotReady, { step: "not_signed_in" | "read" | "unverified" }>> {
  return signedIn(crypto, options, async (own) => {
    const seen = await lookUp(crypto, options, own);
    if ("known" in seen) {
      const ended = await wayBackEnded(crypto, options, own, seen.served);
      return ended ? { ...seen.known, endedByWayBack: true } : seen.known;
    }
    if ("ok" in seen) return seen;
    if (own.replacement === null) await follow(crypto, options, own, seen);
    return replacementsOf(seen, null);
  });
}

/** Whether the hub's answer about the key of this device shows it. */
async function wayBackEnded(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  { session }: Own,
  { certificates, rootKey }: Recovered["served"],
): Promise<boolean> {
  const keyId = toHex(session.deviceKeyId);
  const path = { key_id: keyId };
  const answer = await directory(options).get("/directory/key-standings/{key_id}", { path });
  if (!answer.ok) return false;
  // The state of this device never takes the new root key.
  const viewer = crypto.createViewerState(options.hubRootKey, options.clock);
  try {
    addCertificates(viewer, certificates);
    const standing = fromBase64(answer.data.answer);
    return endedByWayBack(crypto, viewer, session.account, keyId, rootKey, standing);
  } catch {
    // It does not verify, or does not decode, so nobody knows.
    return false;
  } finally {
    viewer.dispose();
  }
}

const replacementsOf = (
  { changes, kept, ended }: Pick<Seen, "changes" | "kept" | "ended">,
  recoveredAt: UnixSeconds | null,
): OwnReplacements => ({
  ...{ ok: true, changes: changes.length, kept, endedAt: ended.at(-1) ?? null, recoveredAt },
});

/**
 * Replaces the account's root key, and with it the recovery phrase: section
 * 6.5 from step 5 on. It signs the change with both root keys, seals the new
 * one to the openers that stay, stores that in the account record and sends
 * it. Both keys are gone once the backups are sealed anew. The record is then
 * `replacing` until the directory shows which root key the account has, and
 * `resumeReplacement` goes on at the next start.
 *
 * Called while the record is `replacing`, it signs a new change with the
 * same new phrase and stores it in place of the first. Whichever of the two
 * the hub records, the new phrase holds.
 *
 * It stores what it learned from the hub in the viewer state too, so the app
 * loads the state again before it saves one it held in memory.
 *
 * # Throws
 *
 * `CryptoError` if `add` cannot open the new root key or comes with a new
 * phrase. Nothing was stored.
 *
 * `AccountRecordChangedError` if another tab replaced the phrase, stored a
 * change to another new phrase or signed this one later. Nothing was sent.
 */
export async function replaceRootKey(
  crypto: WhitespaceCrypto,
  options: ReplaceRootKeyOptions,
): Promise<ReplaceRootKeyResult> {
  const { from, add } = options;
  const keys = from instanceof RootKey ? [from] : [];
  const openers: Openers = { from: null, add: null };
  try {
    // The caller's secrets go at once, whatever becomes of the change.
    if (typeof from !== "string" && !(from instanceof RootKey)) {
      openers.from = openerOf(crypto, from.secret);
    }
    if (add !== undefined) openers.add = openerOf(crypto, add.passkey.secret);
    return await signedIn(crypto, options, (own) => replace(crypto, options, own, openers, keys));
  } finally {
    add?.passkey.secret.fill(0);
    openers.from?.dispose();
    openers.add?.dispose();
    for (const key of keys) key.dispose();
  }
}

/** The one that opens the old root key, and the new one that comes with the change. */
interface Openers {
  from: Opener | null;
  add: Opener | null;
}

/** `keys` takes the root keys that it opens, which its caller disposes. */
async function replace(
  crypto: WhitespaceCrypto,
  options: ReplaceRootKeyOptions,
  own: Own,
  openers: Openers,
  keys: RootKey[],
): Promise<ReplaceRootKeyResult> {
  const ready = await prepare(crypto, options, own);
  if (!ready.ok) {
    if (ready.step !== "replaced_here") return ready;
    const { ok: _, step: __, ...became } = ready;
    const { newPhrase } = options;
    const typed = newPhrase === null ? null : crypto.readPhrase(newPhrase);
    if (!typed?.ok) return { ok: true, ...became, backups: null };
    keys.push(typed.rootKey);
    const backups = await reseal(crypto, options, own.session, [null, typed.rootKey]);
    return { ok: true, ...became, backups };
  }
  const signed = await sign(crypto, options, own, ready, openers, keys);
  if ("ok" in signed) return signed;
  await storeChange(crypto, options, own, signed);
  let result = await submit(crypto, options, own, signed);
  const [from, to] = keys;
  if (to && !result.ok && result.step === "waiting" && isAboutAddress(result.error)) {
    // The hub reads the address again, or another device changed it meanwhile.
    // The person's touch still counts, so the new root key signs once more.
    const { email: _, address_unread: __, ...change } = signed;
    const again = { ...change, ...(await addressForChange(crypto, options, own, to, "insists")) };
    await storeChange(crypto, options, own, again);
    result = await submit(crypto, options, own, again);
  }
  if (!result.ok || result.backups?.behind === 0 || !from || !to) return result;
  return { ...result, backups: await reseal(crypto, options, own.session, [from, to]) };
}

/** The hub refused the change for what it says, or does not say, of the email address. */
const isAboutAddress = (error: ApiError | null): boolean =>
  error instanceof ApiProblem &&
  (error.is("email_consent_missing") || error.is("email_consent_wrong"));

/** Stores a change before it is sent. Throws if another tab went on meanwhile. */
async function storeChange(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  signed: StoredReplacement,
): Promise<void> {
  const stored = await rewrite(options.store, own.info, (parsed) => {
    const before = parsed.replacement;
    const goesOn =
      parsed.info.state === "finalized" &&
      sameBytes(rootPublicOf(crypto, parsed), own.rootPublic) &&
      (before === null ||
        (before.root_key_id === signed.root_key_id && before.signed_at <= signed.signed_at));
    if (!goesOn) return { done: null };
    return { write: reencode(parsed, { replacement: signed }) };
  });
  if (stored === null) throw new AccountRecordChangedError();
}

export interface ResealBackupsOptions extends CreateAccountOptions {
  /** The account's root key, opened for this. The caller disposes it. */
  readonly rootKey: RootKey;
}

/**
 * Seals the backups of earlier root keys to the one that counts, with what the
 * hub keeps of them: `replaceRootKey` does it, and this is for after a stop in
 * between. A device that signed in less than 14 days ago seals none but its
 * own: the hub refuses the others.
 */
export async function resealBackups(
  crypto: WhitespaceCrypto,
  options: ResealBackupsOptions,
): Promise<
  | { readonly ok: true; readonly backups: BackupsLeft | null }
  | { readonly ok: false; readonly step: "not_signed_in" }
> {
  return signedIn(crypto, options, async ({ session }) => ({
    ok: true,
    backups: await reseal(crypto, options, session, [null, options.rootKey]),
  }));
}

async function reseal(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  session: Session,
  keys: readonly [RootKey | null, RootKey],
): Promise<BackupsLeft | null> {
  const viewer = await storedViewer(crypto, options);
  try {
    const hub = signing(options, session);
    const now = (options.clock ?? systemClock)();
    return await sealBackupsAnew(crypto, hub, viewer, session, keys, now);
  } finally {
    viewer.dispose();
  }
}

/**
 * Sends the stored change again and reads what became of it: steps 6 and 7
 * of section 6.5. The app calls it at its start while the record is
 * `replacing`. `null` if no change is stored.
 */
export async function resumeReplacement(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
): Promise<ReplacementResult | null> {
  const result = await signedIn(crypto, options, async (own) =>
    own.replacement === null ? null : submit(crypto, options, own, own.replacement),
  );
  return result !== null && "step" in result && result.step === "not_signed_in" ? null : result;
}

export interface BlockDeviceOptions extends CreateAccountOptions {
  /** The account's root key, opened for this block. The caller disposes it. */
  readonly rootKey: RootKey;
  /** The key id of the other device, 64 lowercase hex digits. */
  readonly device: string;
}

export type BlockDeviceResult =
  /** The device is signed out for good since `endedAt`. */
  | { readonly ok: true; readonly endedAt: number }
  /**
   * This device is new, so the other one is paused, and signed out for good
   * at `dueAt`. Only a replaced phrase lifts that.
   */
  | { readonly ok: true; readonly dueAt: number }
  | { readonly ok: false; readonly step: "not_signed_in" }
  /** The hub did not take the revocation, or its answer was lost. Sending it again is safe. */
  | { readonly ok: false; readonly step: "revocation"; readonly error: ApiError };

/** Revokes another device of the account (section 9.7). */
export async function blockDevice(
  crypto: WhitespaceCrypto,
  options: BlockDeviceOptions,
): Promise<BlockDeviceResult> {
  return signedIn(crypto, options, async ({ session }) => {
    const now = (options.clock ?? systemClock)();
    const { body } = options.rootKey.revokeDevice(session.account, fromHex(options.device), now);
    const answer = await signing(options, session).post(
      "/identity/accounts/{account}/revocations",
      { path: { account: session.accountText }, body },
    );
    if (!answer.ok) return { ok: false, step: "revocation", error: answer.error };
    return "due_at" in answer.data
      ? { ok: true, dueAt: answer.data.due_at }
      : { ok: true, endedAt: answer.data.recorded_at };
  });
}

/**
 * Reads the root key statement and the changes, follows them from the own
 * pin, and stores what it learned. The pin decides which changes there were:
 * an answer with others is refused, because a change that this device signs
 * names the last one. It follows no way back by mail: it is refused too, with
 * what this device knew before.
 */
async function lookUp(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<Seen | Recovered | Extract<NotReady, { readonly step: "read" | "unverified" }>> {
  const hub = directory(options);
  const keys = await hub.get("/directory/hub-keys");
  if (!keys.ok) return { ok: false, step: "read", error: keys.error };
  const answer = await hub.get("/directory/accounts/{account}/root-key", {
    path: { account: own.info.account },
  });
  if (!answer.ok) return { ok: false, step: "read", error: answer.error };
  return learn(crypto, options, (viewer) => {
    try {
      const { account, deviceKeyId } = own.session;
      if (viewer.pinnedRootKey(account) === null) viewer.pinOwnRootKey(account, own.rootPublic);
      addCertificates(viewer, keys.data.certificates);
      const past = () => ({
        changes: viewer.rootKeyChanges(account),
        kept: viewer.rootKeyChangesNaming(account, deviceKeyId, false),
        ended: viewer.rootKeyChangesNaming(account, deviceKeyId, true),
      });
      const recovery = servedRecovery(viewer, account, answer.data);
      if (recovery !== null) {
        const known = replacementsOf(past(), recovery.recoveredAt);
        recovery.dispose();
        const served = { certificates: keys.data.certificates, rootKey: answer.data };
        return { ok: false, step: "unverified", code: "root_key_recovered", known, served };
      }
      const answeredAt = pinServedRootKey(viewer, account, answer.data);
      const seen = past();
      const served = answer.data.changes.map(fromBase64);
      if (served.map(toHex).join() !== seen.changes.map(toHex).join()) {
        return { ok: false, step: "unverified", code: "broken_chain" };
      }
      return {
        ...seen,
        current: viewer.pinnedRootKey(account) ?? own.rootPublic,
        answeredAt,
      };
    } catch (error: unknown) {
      // Bytes that do not decode throw no `CryptoError`.
      const code = error instanceof CryptoError ? error.code : "malformed";
      return { ok: false, step: "unverified", code };
    }
  });
}

/**
 * Step 7 of section 6.5 if the account has another root key than the record
 * knows: stores its public half in the record, and drops the stored change
 * with the same write. The new pin is stored before. A crash between the two
 * leaves the record as it was, so the next call does this again.
 */
async function follow(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  { current }: Seen,
): Promise<"replaced_here" | "replaced_elsewhere" | null> {
  if (sameBytes(current, own.rootPublic)) return null;
  const how = replacedBy(crypto, own.replacement, current);
  // As `forgetRootKey` does: the record gives up the root key here too.
  if (own.info.rootKey === "held") await forgetWayBack(options.store, own.info.account);
  const written = await rewrite(options.store, own.info, (parsed) => {
    if (parsed.info.state !== "finalized") return { done: null };
    // Another tab did it, and may have stored a change of the new key since.
    if (!sameBytes(rootPublicOf(crypto, parsed), own.rootPublic)) return { done: parsed.info };
    return { write: reencode(parsed, { rootPublic: current, replacement: null }) };
  });
  if (written === null) throw new AccountRecordChangedError();
  return how;
}

function replacedBy(
  crypto: WhitespaceCrypto,
  replacement: StoredReplacement | null,
  current: Uint8Array,
): "replaced_here" | "replaced_elsewhere" {
  return replacement?.root_key_id === keyIdOf(crypto, current)
    ? "replaced_here"
    : "replaced_elsewhere";
}

/**
 * When the last change was signed. Of an account whose root key this device
 * put in place, that is its own change: it names the device as going on, and
 * a later one would have put another key in place.
 */
const lastKept = ({ kept }: Seen): number | null => kept.at(-1) ?? null;

/** The most pages one read of the devices takes: over 100000 devices, more than a thief adds in a year. */
const devicePages = 100;

/**
 * Every page of the hub's list of the account's device keys (section 9.7),
 * read by one of them, with the versions of the hub's terms if the account
 * accepted none of them. `error` is `null` if the list does not end, or if
 * `live` says after a page that nobody waits for it any more.
 */
export async function listDevices(
  client: ApiClient,
  account: string,
  live: () => boolean = () => true,
): Promise<
  | {
      readonly ok: true;
      readonly devices: readonly ListedDevice[];
      readonly changedTerms: readonly string[];
      /** Another one with each statement about the email address (`readAddress`), or `null`. */
      readonly emailMark: string | null;
    }
  | { readonly ok: false; readonly error: ApiError | null }
> {
  const devices: ListedDevice[] = [];
  let query: { cursor?: string } = {};
  for (let page = 0; page < devicePages && live(); page += 1) {
    const answer = await client.get("/identity/accounts/{account}/keys", {
      path: { account },
      query,
    });
    if (!answer.ok) return answer;
    devices.push(...answer.data.devices);
    const cursor = answer.data.next_cursor ?? null;
    if (cursor === null) {
      const { changed_terms: changedTerms, email_mark: emailMark = null } = answer.data;
      return { ok: true, devices, changedTerms, emailMark };
    }
    query = { cursor };
  }
  return { ok: false, error: null };
}

interface Ready {
  readonly ok: true;
  readonly seen: Seen;
  readonly devices: readonly ListedDevice[];
  readonly openers: OwnOpeners;
}

/** Step 1 of section 6.5. */
async function prepare(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<Ready | Exclude<PreparationResult, { readonly ok: true }>> {
  const seen = await lookUp(crypto, options, own);
  if ("ok" in seen) return seen;
  const replaced = await follow(crypto, options, own, seen);
  if (replaced === "replaced_here") {
    return { ok: false, step: replaced, at: lastKept(seen), ...toldOf(own.replacement) };
  }
  if (replaced !== null) return { ok: false, step: replaced };
  if (seen.changes.length >= maxChanges) return { ok: false, step: "too_many_changes" };

  const hub = signing(options, own.session);
  const listed = await listDevices(hub, own.info.account);
  if (!listed.ok) {
    return listed.error === null
      ? { ok: false, step: "unverified", code: "over_limit" }
      : { ok: false, step: "read", error: listed.error };
  }
  const { devices } = listed;
  const until = devices.find((d) => d.key_id === toHex(own.session.deviceKeyId))?.new_until;
  if (until !== undefined && until !== null) return { ok: false, step: "too_new", until };
  const openers = await listOpeners(crypto, options, own);
  return openers.ok ? { ok: true, seen, devices, openers } : openers;
}

type NotSigned = Exclude<ReplaceRootKeyResult, { readonly ok: true }>;

/** What a person is told of a change that holds. */
const toldOf = (replacement: StoredReplacement | null) => ({
  only_openers: replacement?.only_openers === true,
  ...(replacement?.address_unread === true && { address_unread: true as const }),
});

/** The root key that goes, and the one that takes over. */
async function bothKeys(
  crypto: WhitespaceCrypto,
  { from, newPhrase, ...options }: ReplaceRootKeyOptions,
  own: Own,
  { seen, openers: listed }: Ready,
  openers: Openers,
  keys: RootKey[],
): Promise<readonly [RootKey, RootKey] | NotSigned> {
  const read = (which: "old" | "new", phrase: string): RootKey | NotSigned => {
    const reading = crypto.readPhrase(phrase);
    if (!reading.ok) return { ok: false, step: "phrase", which, fault: reading.fault };
    keys.push(reading.rootKey);
    const isOld = sameBytes(reading.rootKey.verifyingKey, seen.current);
    const waiting = own.replacement?.root_key_id ?? toHex(reading.rootKey.keyId);
    const right = which === "old" ? isOld : !isOld && waiting === toHex(reading.rootKey.keyId);
    return right ? reading.rootKey : { ok: false, step: "other_root_key", which };
  };
  let old: RootKey;
  if (from instanceof RootKey) {
    if (!sameBytes(from.verifyingKey, seen.current)) {
      return { ok: false, step: "other_root_key", which: "old" };
    }
    old = from;
  } else if (typeof from === "string" || openers.from === null) {
    const typed = read("old", typeof from === "string" ? from : "");
    if ("ok" in typed) return typed;
    old = typed;
  } else {
    const opened = await openOwn(crypto, { ...options, passkey: from }, own, openers.from);
    if ("step" in opened) return opened;
    keys.push(opened.rootKey);
    old = opened.rootKey;
  }
  if (newPhrase !== null) {
    const typed = read("new", newPhrase);
    return "ok" in typed ? typed : [old, typed];
  }
  // Whichever of two changes the hub records, the same new root key holds.
  // So what the person holds afterwards has to be sealed in both of them.
  const stored = own.replacement;
  const opened = stored?.openers?.opened;
  const isListed = listed.openers.some(({ id }) => toHex(id) === opened);
  if (openers.add === null && opened !== undefined && !isListed) {
    return { ok: false, step: "opener_left_out" };
  }
  const by = openers.add ?? openers.from;
  const fresh =
    stored === null
      ? crypto.generateRootKey()
      : by && sealedIn(stored.openers, own.session.account, by);
  if (fresh === null) return { ok: false, step: "not_chosen" };
  keys.push(fresh);
  return [old, fresh];
}

/** The new root key of a stored change, from the copy that is sealed to `opener`, or `null` if none is. */
function sealedIn(
  openers: StoredReplacement["openers"],
  account: Uint8Array,
  opener: Opener,
): RootKey | null {
  for (const share of openers?.shares ?? []) {
    try {
      return opener.openShare(account, fromBase64(openers?.root_key ?? ""), fromBase64(share));
    } catch (error: unknown) {
      if (!(error instanceof CryptoError)) throw error;
    }
  }
  return null;
}

/** Steps 2 and 5 of section 6.5: checks everything and signs. */
async function sign(
  crypto: WhitespaceCrypto,
  options: ReplaceRootKeyOptions,
  own: Own,
  ready: Ready,
  openers: Openers,
  keys: RootKey[],
): Promise<StoredReplacement | NotSigned> {
  const { seen, devices } = ready;
  const stays = new Set(options.keepOpeners);
  const known = ready.openers.openers.filter(({ id }) => stays.has(toHex(id)));
  if (known.length !== stays.size) return { ok: false, step: "list_mismatch" };
  // No device stores a new root key that nobody sees, so one of its openers has to open it first.
  let proves: Opener | null = null;
  if (options.newPhrase === null) {
    proves = openers.add ?? openers.from;
    const stay = openers.add !== null || (proves && stays.has(toHex(proves.id)));
    if (!proves || !stay) return { ok: false, step: "opener_ends" };
  } else if (openers.add !== null) throw new CryptoError("invalid_input");
  // Another tab can have put another account here while the sheet was open.
  const { add } = options;
  const given = openers.add && toHex(openers.add.id);
  if (ready.openers.openers.some(({ id }) => toHex(id) === given)) {
    return { ok: false, step: "opener_known" };
  }
  if (add && !sameBytes(add.passkey.account, own.session.account)) {
    return { ok: false, step: "not_signed_in" };
  }
  const both = await bothKeys(crypto, options, own, ready, openers, keys);
  if ("ok" in both) return both;
  const [rootKey, newRootKey] = both;

  const hub = directory(options);
  if (own.replacement === null && options.newPhrase !== null) {
    // Before anything is stored, so that a wrong answer costs only new words.
    const used = await hub.post("/identity/account-lookups", {
      body: { root_key: toBase64Url(newRootKey.verifyingKey) },
    });
    if (used.ok) return { ok: false, step: "new_phrase_used" };
    const free = used.error instanceof ApiProblem && used.error.is("unknown_account");
    if (!free) return { ok: false, step: "read", error: used.error };
  }

  const address = await addressForChange(crypto, options, own, newRootKey);

  const ownId = toHex(own.session.deviceKeyId);
  const kept = new Map(
    [...devices.filter((d) => d.key_id === ownId), ...options.keep].map((d) => [d.key_id, d]),
  );
  const ended = new Set(devices.map((d) => d.key_id).filter((id) => !kept.has(id)));
  const readable = [...ended].every((id) => /^[0-9a-f]{64}$/.test(id));
  if (!kept.has(ownId) || !readable) return { ok: false, step: "list_mismatch" };
  const answers: { readonly device: ListedDevice; readonly answer: string }[] = [];
  for (const device of kept.values()) {
    const path = { key_id: device.key_id };
    const answer = await hub.get("/directory/key-standings/{key_id}", { path });
    if (!answer.ok) return { ok: false, step: "read", error: answer.error };
    answers.push({ device, answer: answer.data.answer });
  }
  // Every answer, so that none of the revocations in them is lost.
  const wrong = await learn(crypto, options, (viewer) =>
    answers.filter(
      ({ device, answer }) =>
        certifiedAt(viewer, own, device.key_id, answer) !== device.recorded_at,
    ),
  );
  if (wrong.length > 0) return { ok: false, step: "list_mismatch" };

  const now = (options.clock ?? systemClock)();
  const signedAt = unixSeconds(Math.max(now, own.replacement?.signed_at ?? 0));
  const previous = seen.changes.at(-1);
  const change = rootKey.change({
    account: own.session.account,
    hubRootKey: options.hubRootKey,
    newRootKey,
    previous: previous ?? null,
    keep: [...kept.keys()].map(fromHex),
    end: listedAsEnded([...ended], maxListed - kept.size).map(fromHex),
    signedAt,
  });
  const { account } = own.session;
  const { statement } = newRootKey.signBackupKey(account, 1, signedAt).body;
  // The device that wrote a backup may be gone, and after this nobody has the old root key.
  const earlier = options.loseEarlierBackups === true ? null : ready.openers.earlierBackups;
  const backupKeys = backupKeysOf(rootKey, account, earlier);
  if (backupKeys === null) return { ok: false, step: "earlier_backups_closed" };
  let earlierBackups: Uint8Array;
  try {
    earlierBackups = backupKeys.sealFor(newRootKey);
  } finally {
    backupKeys.dispose();
  }
  const { list } = ready.openers;
  const sealed =
    list === null && openers.add === null
      ? null
      : sealedTo(crypto, options, own, list, newRootKey, openers.add, signedAt);
  if (sealed && "ok" in sealed) return sealed;
  if (proves !== null) {
    const copy = sealed && sealedIn(sealed, own.session.account, proves);
    if (!copy) throw new CryptoError("unexpected");
    copy.dispose();
  }
  return {
    change: toBase64Url(change),
    root_key_id: toHex(newRootKey.keyId),
    signed_at: signedAt,
    backup: { statement, recipient: keyHash(crypto, newRootKey.backupKey) },
    earlier_backups: toBase64Url(earlierBackups),
    ...(sealed && { openers: { ...sealed, ...(proves && { opened: toHex(proves.id) }) } }),
    ...(options.newPhrase === null && { only_openers: true }),
    ...address,
  };
}

/** The first list of openers of the new root key, with a copy of it for each that stays and for `added`, the one of `options.add`. */
function sealedTo(
  crypto: WhitespaceCrypto,
  options: ReplaceRootKeyOptions,
  own: Own,
  list: string | null,
  newRootKey: RootKey,
  added: Opener | null,
  signedAt: UnixSeconds,
): NonNullable<StoredReplacement["openers"]> | NotVerified {
  const before = verifiedOpeners(crypto, options, own, list);
  if ("ok" in before) return before;
  const { add: named } = options;
  let add: OpenerEntry | null = null;
  try {
    if (added !== null && named !== undefined) {
      add = added.entry({
        account: own.session.account,
        hubRootKey: options.hubRootKey,
        rootKey: newRootKey.verifyingKey,
        credentialId: named.passkey.id,
        name: named.name,
        madeAt: signedAt,
      });
    }
    const keep = before.openers
      .map(({ id }) => id)
      .filter((id) => options.keepOpeners.includes(toHex(id)));
    const { envelope, shares } = newRootKey.signOpeners({ before, keep, add, signedAt });
    return {
      list: toBase64Url(envelope),
      shares: shares.map(({ share }) => toBase64Url(share)),
      root_key: toBase64Url(newRootKey.verifyingKey),
    };
  } finally {
    add?.dispose();
    before.dispose();
  }
}

/** When the hub recorded the device by its signed answer, or `null` if that does not say it acts. */
function certifiedAt(
  viewer: ViewerState,
  own: Own,
  keyId: string,
  answer: string,
): UnixSeconds | null {
  try {
    return viewer.verifyStanding(own.session.account, fromHex(keyId), fromBase64(answer));
  } catch {
    // It does not verify, or does not decode.
    return null;
  }
}

/**
 * The devices that a change names as ended, of `ended` in the order the hub
 * recorded them. If there is no room for all, those it recorded first and
 * last, half each (section 9.6). What the ones in the middle signed no
 * longer verifies.
 */
export function listedAsEnded(ended: readonly string[], room: number): readonly string[] {
  if (ended.length <= room) return ended;
  const first = Math.floor(Math.max(room, 0) / 2);
  return [...ended.slice(0, first), ...ended.slice(ended.length - (Math.max(room, 0) - first))];
}

/** Steps 6 and 7 of section 6.5, once. */
async function submit(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
  replacement: StoredReplacement,
): Promise<ReplacementResult> {
  const { change, openers, backup, earlier_backups, email } = replacement;
  const only_openers = replacement.only_openers === true;
  const sent = await signing(options, own.session).post(
    "/identity/accounts/{account}/root-key-changes",
    {
      path: { account: own.info.account },
      body: {
        change,
        ...(openers && { openers: { openers: openers.list, shares: [...openers.shares] } }),
        ...(openers?.opened !== undefined && { opened: openers.opened }),
        // With the change, so that the other devices back up again at once.
        backup_key: backup.statement,
        earlier_backups,
        ...(email && { email_consent: email.consent, email_salt: email.salt }),
      },
    },
  );
  const error = sent.ok ? null : sent.error;
  const seen = await lookUp(crypto, options, own);
  if ("ok" in seen) {
    const unread = seen.step === "read" ? seen.error : null;
    return { ok: false, step: "waiting", error: error ?? unread, only_openers };
  }
  let replaced = await follow(crypto, options, { ...own, replacement }, seen);
  const at = replaced === null ? null : lastKept(seen);
  if (replaced === null && seen.answeredAt > replacement.signed_at + changeLifetime) {
    const left = { dropped: false, root: own.rootPublic };
    await rewrite(options.store, own.info, (parsed) => {
      left.dropped = parsed.replacement?.change === replacement.change;
      if (left.dropped) return { write: reencode(parsed, { replacement: null }) };
      if (parsed.info.state === "finalized") left.root = rootPublicOf(crypto, parsed).slice();
      return { done: parsed.info };
    });
    if (left.dropped) return { ok: false, step: "expired", only_openers };
    // Another tab went on: it signed anew, or it finished.
    if (!sameBytes(left.root, own.rootPublic)) {
      replaced = replacedBy(crypto, replacement, left.root);
    }
  }
  if (replaced === "replaced_here") {
    const hub = signing(options, own.session);
    const backups = await backupsLeft(hub, replacement.backup.recipient);
    // Without the hub's list nobody knows whether a backup still needs them.
    if (backups?.behind === 0) await dropEarlierKeys(hub, replacement.root_key_id);
    return { ok: true, at, backups, ...toldOf(replacement) };
  }
  if (replaced !== null) return { ok: false, step: replaced };
  return { ok: false, step: "waiting", error, only_openers };
}
