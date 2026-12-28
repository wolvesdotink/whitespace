// Replacing the recovery phrase and blocking a device, on a signed-in
// device: identity protocol sections 6.5, 9.6 and 9.7.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type components,
  createApiClient,
} from "@whitespace/api-client";
import {
  type AccountRecord,
  AccountRecordChangedError,
  AccountRecordDamagedError,
  type CreateAccountOptions,
  keyIdOf,
  type OpenRootKeyResult,
  openKeys,
  openRootKey,
  reencode,
  rewrite,
  rootPublicOf,
  type StoredReplacement,
  sameBytes,
  withRecord,
} from "./account.ts";
import { type BackupsLeft, backupsLeft, sealBackupsAnew } from "./backupPhrase.ts";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type PhraseFault,
  type RootKey,
  type Session,
  systemClock,
  type UnixSeconds,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, keyHash, pinServedRootKey } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { loadViewerState, saveViewerState } from "./store.ts";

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
  | { readonly ok: true; readonly devices: readonly ListedDevice[] }
  | NotReady
  /** The change this device sent earlier was recorded: the new phrase holds. */
  | { readonly ok: false; readonly step: "replaced_here"; readonly at: number | null };

export interface ReplacePhraseOptions extends CreateAccountOptions {
  /** The account's phrase as the person typed it. */
  readonly oldPhrase: string;
  /**
   * The phrase that takes over: of a new `RootKey`, once the person
   * confirmed that they wrote it down. While the record is `replacing`, the
   * same one again, typed from their paper.
   */
  readonly newPhrase: string;
  /**
   * The other devices that stay signed in, as `prepareReplacement` gave them
   * and the person saw them. Every other device ends.
   */
  readonly keep: readonly ListedDevice[];
}

/** What became of the stored change after it was sent. */
export type ReplacementResult =
  /**
   * The new phrase holds, and the old one can be destroyed. `at` is when the
   * recorded change was signed, one of `OwnReplacements.kept`, or `null` if
   * another tab finished it and this one did not read it in the directory.
   * `backups` is what the new phrase does not open of the messages, or `null`
   * if the hub did not say. While some are `behind`, only the old phrase opens
   * them, and `resealBackups` takes both.
   */
  | { readonly ok: true; readonly at: number | null; readonly backups: BackupsLeft | null }
  /**
   * The hub's directory does not show the change yet, and either phrase can
   * hold: the person keeps both papers. `resumeReplacement` sends it again.
   * `error` is what the hub or the network answered, or `null` if the hub
   * took the change. A refusal is not signed, so it decides nothing: after
   * `revoked`, call `replacePhrase` again with the two phrases.
   */
  | { readonly ok: false; readonly step: "waiting"; readonly error: ApiError | null }
  /** The hub can no longer record the change. The old phrase still holds. */
  | { readonly ok: false; readonly step: "expired" }
  | ReplacedElsewhere;

export type ReplacePhraseResult =
  | ReplacementResult
  | NotReady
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
  /** The list of devices does not match what the hub signed. */
  | { readonly ok: false; readonly step: "list_mismatch" };

/** After this many seconds the hub cannot record a change any more (section 6.5, step 7). */
const changeLifetime = 86_700;
const maxChanges = 32;
const maxListed = 1024;

/** The open account record of a signed-in device. */
export interface Own {
  readonly info: AccountRecord;
  readonly rootPublic: Uint8Array;
  readonly session: Session;
  readonly replacement: StoredReplacement | null;
}

/** What the directory says of the account, verified from its pinned root key. */
interface Seen {
  readonly current: Uint8Array;
  readonly changes: readonly Uint8Array[];
  /** When the changes that list this device as going on, or as ended, were signed. */
  readonly kept: readonly UnixSeconds[];
  readonly ended: readonly UnixSeconds[];
  readonly answeredAt: UnixSeconds;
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
    return ready.ok ? { ok: true, devices: ready.devices } : ready;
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
    if ("ok" in seen) return seen;
    if (own.replacement === null) await follow(crypto, options, own, seen);
    const { changes, kept, ended } = seen;
    return { ok: true, changes: changes.length, kept, endedAt: ended.at(-1) ?? null };
  });
}

/**
 * Replaces the account's root key, and with it the recovery phrase: section
 * 6.5 from step 5 on. It signs the change with both root keys, stores it in
 * the account record, wipes both keys and sends it. The record is then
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
 * `AccountRecordChangedError` if another tab replaced the phrase, stored a
 * change to another new phrase or signed this one later. Nothing was sent.
 */
export async function replacePhrase(
  crypto: WhitespaceCrypto,
  options: ReplacePhraseOptions,
): Promise<ReplacePhraseResult> {
  return signedIn(crypto, options, async (own) => {
    const ready = await prepare(crypto, options, own);
    if (!ready.ok) {
      if (ready.step !== "replaced_here") return ready;
      return { ok: true, at: ready.at, backups: await resealWith(crypto, options, own.session) };
    }
    const signed = await sign(crypto, options, own, ready);
    if ("ok" in signed) return signed;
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
    const result = await submit(crypto, options, own, signed);
    if (!result.ok || result.backups?.behind === 0) return result;
    return { ...result, backups: await resealWith(crypto, options, own.session) };
  });
}

/**
 * Seals the backups that the old phrase opens to the new one, which is the
 * account's by now: `replacePhrase` does it, and this is for after a stop in
 * between. A device that signed in less than 14 days ago seals none but its
 * own: the hub refuses the others.
 */
export async function resealBackups(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & Pick<ReplacePhraseOptions, "oldPhrase" | "newPhrase">,
): Promise<
  | { readonly ok: true; readonly backups: BackupsLeft | null }
  | { readonly ok: false; readonly step: "not_signed_in" }
  | Extract<ReplacePhraseResult, { readonly step: "phrase" | "other_root_key" }>
> {
  const right = await openRootKey(crypto, options.store, options.newPhrase);
  if (!right.ok) return right.step === "not_signed_in" ? right : { ...right, which: "new" };
  right.rootKey.dispose();
  const old = crypto.readPhrase(options.oldPhrase);
  if (!old.ok) return { ok: false, step: "phrase", which: "old", fault: old.fault };
  old.rootKey.dispose();
  return signedIn(crypto, options, async ({ session }) => ({
    ok: true,
    backups: await resealWith(crypto, options, session),
  }));
}

/** `null` also for a text that is no phrase. */
async function resealWith(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions & Pick<ReplacePhraseOptions, "oldPhrase" | "newPhrase">,
  session: Session,
): Promise<BackupsLeft | null> {
  const [from, to] = [crypto.readPhrase(options.oldPhrase), crypto.readPhrase(options.newPhrase)];
  const viewer = await storedViewer(crypto, options);
  try {
    if (!from.ok || !to.ok) return null;
    const hub = signing(options, session);
    const now = (options.clock ?? systemClock)();
    const keys = [from.rootKey, to.rootKey] as const;
    return await sealBackupsAnew(crypto, hub, viewer, session.accountText, keys, now);
  } finally {
    viewer.dispose();
    for (const reading of [from, to]) if (reading.ok) reading.rootKey.dispose();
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
  /** The account's phrase as the person typed it. */
  readonly phrase: string;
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
  | Exclude<OpenRootKeyResult, { readonly ok: true }>
  /** The hub did not take the revocation, or its answer was lost. Sending it again is safe. */
  | { readonly ok: false; readonly step: "revocation"; readonly error: ApiError };

/** Revokes another device of the account with the phrase (section 9.7). */
export async function blockDevice(
  crypto: WhitespaceCrypto,
  options: BlockDeviceOptions,
): Promise<BlockDeviceResult> {
  return signedIn(crypto, options, async ({ session }) => {
    const opened = await openRootKey(crypto, options.store, options.phrase);
    if (!opened.ok) return opened;
    const { rootKey } = opened;
    try {
      const now = (options.clock ?? systemClock)();
      const { body } = rootKey.revokeDevice(session.account, fromHex(options.device), now);
      const answer = await signing(options, session).post(
        "/identity/accounts/{account}/revocations",
        { path: { account: session.accountText }, body },
      );
      if (!answer.ok) return { ok: false, step: "revocation", error: answer.error };
      return "due_at" in answer.data
        ? { ok: true, dueAt: answer.data.due_at }
        : { ok: true, endedAt: answer.data.recorded_at };
    } finally {
      rootKey.dispose();
    }
  });
}

/** Runs `run` with the keys of the `finalized` record, and releases them. */
export async function signedIn<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  run: (own: Own) => Promise<T>,
): Promise<T | { readonly ok: false; readonly step: "not_signed_in" }> {
  const own = await withRecord<Own>(options.store, (parsed) => {
    if (parsed.info.state !== "finalized") return null;
    const { rootPublic, session } = openKeys(crypto, options.hubRootKey, parsed);
    if (session === null) throw new AccountRecordDamagedError();
    return { info: parsed.info, rootPublic, session, replacement: parsed.replacement };
  });
  if (own === null) return { ok: false, step: "not_signed_in" };
  try {
    return await run(own);
  } finally {
    own.session.dispose();
  }
}

/** A client whose requests `session` signs. */
export function signing(options: CreateAccountOptions, session: Session): ApiClient {
  return createApiClient({
    baseUrl: options.baseUrl,
    signer: session.signer(options.clock ?? systemClock),
    allowCleartextSigning: options.allowCleartextSigning === true,
    ...(options.fetch !== undefined && { fetch: options.fetch }),
  });
}

/**
 * A client for the directory that goes past the browser's HTTP cache, which
 * can hold an answer from before the change for 12 hours.
 */
function directory(options: CreateAccountOptions): ApiClient {
  const send = options.fetch ?? ((input: string, init: RequestInit) => fetch(input, init));
  return createApiClient({
    baseUrl: options.baseUrl,
    fetch: (input, init) => send(input, { ...init, cache: "reload" }),
  });
}

/**
 * Reads the root key statement and the changes, follows them from the own
 * pin, and stores what it learned. The pin decides which changes there were:
 * an answer with others is refused, because a change that this device signs
 * names the last one.
 */
async function lookUp(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  own: Own,
): Promise<Seen | Extract<NotReady, { readonly step: "read" | "unverified" }>> {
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
      const answeredAt = pinServedRootKey(viewer, account, answer.data);
      const changes = viewer.rootKeyChanges(account);
      const served = answer.data.changes.map(fromBase64);
      if (served.map(toHex).join() !== changes.map(toHex).join()) {
        return { ok: false, step: "unverified", code: "broken_chain" };
      }
      return {
        current: viewer.pinnedRootKey(account) ?? own.rootPublic,
        changes,
        kept: viewer.rootKeyChangesNaming(account, deviceKeyId, false),
        ended: viewer.rootKeyChangesNaming(account, deviceKeyId, true),
        answeredAt,
      };
    } catch (error: unknown) {
      // Bytes that do not decode throw no `CryptoError`.
      const code = error instanceof CryptoError ? error.code : "malformed";
      return { ok: false, step: "unverified", code };
    }
  });
}

/** Runs `read` on the stored viewer state and stores the state after it. */
async function learn<T>(
  crypto: WhitespaceCrypto,
  options: CreateAccountOptions,
  read: (viewer: ViewerState) => T,
): Promise<T> {
  const viewer = await storedViewer(crypto, options);
  try {
    const result = read(viewer);
    await saveViewerState(options.store, viewer);
    return result;
  } finally {
    viewer.dispose();
  }
}

/** The stored viewer state, or a new one if there is none that loads. */
async function storedViewer(
  crypto: WhitespaceCrypto,
  { store, hubRootKey, clock }: CreateAccountOptions,
): Promise<ViewerState> {
  try {
    const stored = await loadViewerState(crypto, store, hubRootKey, clock);
    if (stored !== null) return stored;
  } catch (error: unknown) {
    if (!(error instanceof CryptoError)) throw error;
  }
  return crypto.createViewerState(hubRootKey, clock);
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
  if (how === "replaced_here" && own.replacement !== null) {
    // The other devices back up again once the hub has it. If it does not
    // arrive, they ask for the phrase.
    const { statement } = own.replacement.backup;
    await signing(options, own.session).put("/identity/backup-key", { body: { statement } });
  }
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
    if (cursor === null) return { ok: true, devices, changedTerms: answer.data.changed_terms };
    query = { cursor };
  }
  return { ok: false, error: null };
}

interface Ready {
  readonly ok: true;
  readonly seen: Seen;
  readonly devices: readonly ListedDevice[];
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
  if (replaced === "replaced_here") return { ok: false, step: replaced, at: lastKept(seen) };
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
  return { ok: true, seen, devices };
}

/** Steps 2 and 5 of section 6.5: checks everything, signs, and wipes both root keys. */
async function sign(
  crypto: WhitespaceCrypto,
  options: ReplacePhraseOptions,
  own: Own,
  { seen, devices }: Ready,
): Promise<StoredReplacement | Exclude<ReplacePhraseResult, { readonly ok: true }>> {
  const opened: RootKey[] = [];
  try {
    for (const which of ["old", "new"] as const) {
      const reading = crypto.readPhrase(which === "old" ? options.oldPhrase : options.newPhrase);
      if (!reading.ok) return { ok: false, step: "phrase", which, fault: reading.fault };
      opened.push(reading.rootKey);
      const isOld = sameBytes(reading.rootKey.verifyingKey, seen.current);
      const waiting = own.replacement?.root_key_id ?? toHex(reading.rootKey.keyId);
      const right = which === "old" ? isOld : !isOld && waiting === toHex(reading.rootKey.keyId);
      if (!right) return { ok: false, step: "other_root_key", which };
    }
    const [rootKey, newRootKey] = opened;
    if (rootKey === undefined || newRootKey === undefined) throw new CryptoError("unexpected");

    const hub = directory(options);
    if (own.replacement === null) {
      // Before anything is stored, so that a wrong answer costs only new words.
      const used = await hub.post("/identity/account-lookups", {
        body: { root_key: toBase64Url(newRootKey.verifyingKey) },
      });
      if (used.ok) return { ok: false, step: "new_phrase_used" };
      const free = used.error instanceof ApiProblem && used.error.is("unknown_account");
      if (!free) return { ok: false, step: "read", error: used.error };
    }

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
    const { statement } = newRootKey.signBackupKey(own.session.account, 1, signedAt).body;
    return {
      change: toBase64Url(change),
      root_key_id: toHex(newRootKey.keyId),
      signed_at: signedAt,
      backup: { statement, recipient: keyHash(crypto, newRootKey.backupKey) },
    };
  } finally {
    for (const key of opened) key.dispose();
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
  const sent = await signing(options, own.session).post(
    "/identity/accounts/{account}/root-key-changes",
    { path: { account: own.info.account }, body: { change: replacement.change } },
  );
  const error = sent.ok ? null : sent.error;
  const seen = await lookUp(crypto, options, own);
  if ("ok" in seen) {
    const unread = seen.step === "read" ? seen.error : null;
    return { ok: false, step: "waiting", error: error ?? unread };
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
    if (left.dropped) return { ok: false, step: "expired" };
    // Another tab went on: it signed anew, or it finished.
    if (!sameBytes(left.root, own.rootPublic)) {
      replaced = replacedBy(crypto, replacement, left.root);
    }
  }
  if (replaced === "replaced_here") {
    const hub = signing(options, own.session);
    return { ok: true, at, backups: await backupsLeft(hub, replacement.backup.recipient) };
  }
  if (replaced !== null) return { ok: false, step: replaced };
  return { ok: false, step: "waiting", error };
}
