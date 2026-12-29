// The way back by mail for somebody who lost every device and every way in
// (identity protocol section 23.4): this device makes the key that begins it,
// and 14 days later the hub takes the last step only from the same key.

import { type ApiClient, type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import {
  type AccountRecord,
  type CreateAccountOptions,
  checkSlotFree,
  readAccountRecord,
  StoreOccupiedError,
  storeEnrolled,
} from "./account.ts";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type RootKey,
  type Session,
  systemClock,
  unixSeconds,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, pinServedRootKey, servedRecovery, shaped } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { directory, signing } from "./own.ts";
import { deleteViewerState, type SecretStore } from "./store.ts";
import {
  change,
  forgetWayBack,
  of,
  type SignedStep,
  type WayBackTimes,
  withKept,
  without,
} from "./wayBackStore.ts";

export interface WayBackOptions extends CreateAccountOptions {
  /** The account id, 32 hex digits. */
  readonly account: string;
}

export interface BeginWayBackOptions extends WayBackOptions {
  readonly handle: string | null;
  readonly address: string;
  /** The code from the mail. */
  readonly code: string;
}

type Failed = { readonly ok: false; readonly error: ApiError };

const timesOf = (view: components["schemas"]["RecoveryView"]): WayBackTimes => ({
  startedAt: unixSeconds(view.started_at),
  opensAt: unixSeconds(view.opens_at),
  endsAt: unixSeconds(view.ends_at),
});

/** The one that `session` began, and none that began after it. */
const by =
  ({ deviceKeyId }: Session) =>
  ({ device }: { readonly device: string }) =>
    device === toHex(deviceKeyId);

/**
 * Begins the way back into `account`. The key is stored before the hub hears of
 * it, so after a lost answer the same call goes on with the same key, and the
 * hub takes it as a repeat. A refusal leaves nothing behind that this call made,
 * unless the hub took the key from another tab meanwhile.
 */
export async function beginWayBack(
  crypto: WhitespaceCrypto,
  options: BeginWayBackOptions,
): Promise<{ readonly ok: true; readonly times: WayBackTimes } | Failed> {
  const { store, account, handle, address, code } = options;
  const made = crypto.generateSession(fromHex(account), options.hubRootKey);
  const before: { session: Session | null } = { session: null };
  const entry = (session: Session, times: WayBackTimes | null) => ({
    known: { account, handle, times },
    device: toHex(session.deviceKeyId),
    key: session.exportForDeviceStorage(),
    last: null,
  });
  try {
    await change(store, (kept) => {
      const own = kept.find(of(account));
      before.session?.dispose();
      before.session = own ? crypto.restoreSession(own.key, options.hubRootKey) : null;
      return own ? kept : [...kept, entry(made, null)];
    });
    const session = before.session ?? made;
    const answer = await signing(options, session).put("/identity/accounts/{account}/recovery", {
      path: { account },
      body: { address, code, device_key: toBase64Url(session.deviceKey) },
    });
    if (answer.ok) {
      const times = timesOf(answer.data);
      // Another tab may have deleted the key since. The hub waits for this one.
      await change(store, (kept) => {
        const last = kept.find(by(session))?.last ?? null;
        return [...without(account)(kept), { ...entry(session, times), last }];
      });
      return { ok: true, times };
    }
    const { error } = answer;
    if (before.session === null && error instanceof ApiProblem && error.status < 500) {
      await change(store, (kept) =>
        kept.filter((one) => !by(made)(one) || one.known.times !== null),
      );
    }
    return answer;
  } finally {
    made.dispose();
    before.session?.dispose();
  }
}

interface Told {
  readonly ok: true;
  readonly times: WayBackTimes | null;
  /** Where the code of the last step goes. `null` before the day on which this device can take it. */
  readonly address: string | null;
  /** The account's, if the hub took the last step before and its answer got lost. */
  readonly record?: AccountRecord;
}

/**
 * Asks the hub about one that this device began. `times` is `null` if none
 * runs. The key stays then: only the person gives it up, with `forgetWayBack`.
 * If the hub took a last step whose answer got lost, this ends it as
 * `finishWayBack` does, and can throw as that does.
 */
export async function readWayBack(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
): Promise<Told | Failed> {
  const { store, account } = options;
  const own = await openKept(crypto, options);
  const over = { ok: true, times: null, address: null } as const;
  const finished = async (): Promise<Told> => {
    const record = await enrolled(store, account);
    return record === null ? over : { ...over, record };
  };
  if (own === null) return finished();
  try {
    const hub = signing(options, own.session);
    const answer = await hub.get("/identity/accounts/{account}/recovery", { path: { account } });
    if (answer.ok) {
      const times = timesOf(answer.data);
      await change(store, (kept) =>
        kept.map((one) =>
          by(own.session)(one) ? { ...one, known: { ...one.known, times } } : one,
        ),
      );
      return { ok: true, times, address: answer.data.to_sign?.address ?? null };
    }
    if (!isOver(answer.error)) return answer;
  } finally {
    own.session.dispose();
    own.rootKey?.dispose();
  }
  if (own.step === null) return finished();
  // The hub looks at no code for a step that it took.
  const taken = await finish(crypto, options, "00000000", null);
  if (taken.ok) return { ...over, record: taken.record };
  return taken.step === "hub" ? { ok: false, error: taken.error } : over;
}

/** The hub forgets the key with the attempt, and then knows no such signer. One that it ended goes on with nothing. */
const isOver = (error: ApiError): boolean =>
  error instanceof ApiProblem &&
  (error.is("recovery_over") || error.is("wrong_signer") || error.is("revoked"));

/** Has the code of the last step sent to the account's address. */
export async function askWayBackCode(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
): Promise<{ readonly ok: true } | WayBackRefusal> {
  const own = await openKept(crypto, options);
  if (own === null) return { ok: false, step: "over" };
  try {
    const path = { account: options.account };
    const hub = signing(options, own.session);
    const asked = await hub.post("/identity/accounts/{account}/recovery/codes", { path });
    return asked.ok ? { ok: true } : refusal(asked.error);
  } finally {
    own.session.dispose();
    own.rootKey?.dispose();
  }
}

export type WayBackRefusal =
  /** It was stopped, it ran out, or this device never began one. */
  | { readonly ok: false; readonly step: "over" }
  /** The 14 days are not over. */
  | { readonly ok: false; readonly step: "not_ready" }
  /** The hub refused, such as the code, or did not answer. The same call goes on. */
  | { readonly ok: false; readonly step: "hub"; readonly error: ApiError };

export type FinishWayBackResult =
  /** The account is this device's. The record is `finalized` and holds the new root key. */
  | { readonly ok: true; readonly record: AccountRecord }
  | WayBackRefusal
  /** What the hub gave out to sign does not verify. Nothing was sent. */
  | { readonly ok: false; readonly step: "unverified"; readonly code: ErrorCode };

function refusal(error: ApiError): WayBackRefusal {
  if (isOver(error)) return { ok: false, step: "over" };
  if (error instanceof ApiProblem && error.is("recovery_not_ready")) {
    return { ok: false, step: "not_ready" };
  }
  return { ok: false, step: "hub", error };
}

/** What a new signature with the same root key answers. */
const STALE = ["devices_changed", "broken_chain", "email_consent_wrong", "expired"] as const;

/**
 * Takes the account: makes the new root key, signs with it what the hub gives
 * out, and sends that with the code from the mail. All of it is stored before
 * it is sent, since a hub that took it knows no other root key any more. The
 * account record then holds the root key, as after a sign-up, until a passkey
 * or the recovery phrase has it. If another tab took the account already, that
 * record is the answer.
 *
 * `address` is the one that the person saw. The new root key signs for no other.
 *
 * Throws `StoreOccupiedError` if the store holds the record of another account.
 */
export function finishWayBack(
  crypto: WhitespaceCrypto,
  options: WayBackOptions & { readonly code: string; readonly address: string },
): Promise<FinishWayBackResult> {
  return finish(crypto, options, options.code, options.address);
}

/** With `address` `null` it signs nothing anew. */
async function finish(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
  code: string,
  address: string | null,
): Promise<FinishWayBackResult> {
  let result: FinishWayBackResult | StoreOccupiedError;
  try {
    result = await take(crypto, options, code, address);
    if (result.ok) return result;
  } catch (error: unknown) {
    if (!(error instanceof StoreOccupiedError)) throw error;
    result = error;
  }
  const record = await enrolled(options.store, options.account);
  if (record !== null) return { ok: true, record };
  if (result instanceof StoreOccupiedError) throw result;
  return result;
}

/** The record of `account`, if this device has it by now. */
async function enrolled(store: SecretStore, account: string): Promise<AccountRecord | null> {
  const record = await readAccountRecord(store);
  return record?.account === account && record.state === "finalized" ? record : null;
}

async function take(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
  code: string,
  address: string | null,
): Promise<FinishWayBackResult> {
  const { store, account } = options;
  await checkSlotFree(store);
  for (let sent = 0; ; ) {
    const own = await openKept(crypto, options);
    if (own === null) return { ok: false, step: "over" };
    const { session } = own;
    let { rootKey, step } = own;
    try {
      const hub = signing(options, session);
      if (rootKey === null || step === null) {
        if (address === null) return { ok: false, step: "over" };
        rootKey ??= crypto.generateRootKey();
        const signed = await sign(crypto, options, hub, session, rootKey, address);
        if ("ok" in signed) return signed;
        step = signed;
        // Another tab was first, and its step can be at the hub already.
        if (!(await keepStep(store, session, rootKey, { step, refused: null }))) continue;
      }
      const answer = await hub.post("/identity/accounts/{account}/recovery/finish", {
        path: { account },
        body: { ...step, code },
      });
      sent += 1;
      if (answer.ok) {
        const record = await storeEnrolled(store, session, rootKey);
        // The account is this device's now, whatever stays behind. The viewer
        // state is of an account that was here before, and `forgetRootKey`
        // ends the keys.
        await deleteViewerState(store).catch(() => {});
        await forgetWayBack(store, account).catch(() => {});
        return { ok: true, record };
      }
      const { error } = answer;
      const isStale = error instanceof ApiProblem && STALE.some((stale) => error.is(stale));
      if (sent === 3 || !isStale) return refusal(error);
      // The hub did not take it. The root key stays the same.
      await keepStep(store, session, rootKey, { step: null, refused: step });
    } finally {
      session.dispose();
      rootKey?.dispose();
    }
  }
}

/** The keys of the way back into `account`, which the caller disposes. */
function openKept(
  crypto: WhitespaceCrypto,
  { store, account, hubRootKey }: WayBackOptions,
): Promise<{ session: Session; rootKey: RootKey | null; step: SignedStep | null } | null> {
  return withKept(store, (kept) => {
    const own = kept.find(of(account));
    if (own === undefined) return null;
    const rootKey = own.last && crypto.restoreRootKey(own.last.rootKey);
    try {
      const session = crypto.restoreSession(own.key, hubRootKey);
      return { session, rootKey, step: own.last?.step ?? null };
    } catch (error: unknown) {
      rootKey?.dispose();
      throw error;
    }
  });
}

/**
 * Stores `rootKey` with `step`, and resolves whether it did. A step that is
 * there can have reached the hub from another tab, so only `refused` gives way,
 * and nothing is stored for a way back that another tab ended, also if it began
 * the next one: the step certifies the device key of `session` alone.
 */
async function keepStep(
  store: SecretStore,
  session: Session,
  rootKey: RootKey,
  { step, refused }: { readonly step: SignedStep | null; readonly refused: SignedStep | null },
): Promise<boolean> {
  let isStored = false;
  await change(store, (kept) => {
    const own = kept.find(by(session));
    isStored = own !== undefined && own.last?.step?.recovery === refused?.recovery;
    if (own === undefined || !isStored) return kept;
    const last = { rootKey: rootKey.exportForDeviceStorage(), step };
    return kept.map((one) => (one === own ? { ...one, last } : one));
  });
  return isStored;
}

/** Signs what the hub gives out, after it verified that the lost root key allowed it. */
async function sign(
  crypto: WhitespaceCrypto,
  options: WayBackOptions,
  hub: ApiClient,
  session: Session,
  rootKey: RootKey,
  address: string,
): Promise<SignedStep | Exclude<FinishWayBackResult, { readonly ok: true }>> {
  const path = { account: options.account };
  const attempt = await hub.get("/identity/accounts/{account}/recovery", { path });
  if (!attempt.ok) return refusal(attempt.error);
  const toSign = attempt.data.to_sign ?? null;
  if (toSign === null) return { ok: false, step: "not_ready" };
  if (toSign.address !== address) return { ok: false, step: "unverified", code: "malformed" };
  const open = directory(options);
  // A browser can keep an answer from before a new root key for 12 hours.
  const cache = "reload";
  const keys = await open.get("/directory/hub-keys", { cache });
  if (!keys.ok) return refusal(keys.error);
  const served = await open.get("/directory/accounts/{account}/root-key", { path, cache });
  if (!served.ok) return refusal(served.error);

  const { account } = session;
  const { hubRootKey, clock = systemClock } = options;
  // This device knows nothing of the account, so it can only believe the hub.
  const viewer = crypto.createViewerState(hubRootKey, clock);
  try {
    return shaped(() => {
      addCertificates(viewer, keys.data.certificates);
      const earlier = servedRecovery(viewer, account, served.data);
      try {
        if (earlier !== null) viewer.takeRecovery(earlier);
      } finally {
        earlier?.dispose();
      }
      pinServedRootKey(viewer, account, served.data);
      const oldRootKey = viewer.rootKeyPin(account);
      if (oldRootKey === null) throw new CryptoError("unexpected");
      const consent = fromBase64(toSign.consent);
      const before = viewer.verifyRecoveryConsent(account, consent, null);
      try {
        const signedAt = clock();
        const recovery = rootKey.recover({
          account,
          hubRootKey,
          oldRootKey,
          previous: viewer.rootKeyChanges(account).at(-1) ?? null,
          end: toSign.devices.map(fromHex),
          consent,
          signedAt,
        });
        const { envelope, salt } = rootKey.signRecoveryConsent({
          ...{ before, signedAt },
          address: { text: address, wayBack: true },
        });
        if (salt === null) throw new CryptoError("unexpected");
        return {
          recovery: toBase64Url(recovery),
          certificate: toBase64Url(rootKey.certifyDevice(account, session.deviceKey, signedAt)),
          email_consent: toBase64Url(envelope),
          email_salt: toBase64Url(salt),
        };
      } finally {
        before.dispose();
      }
    });
  } catch (error: unknown) {
    if (!(error instanceof CryptoError)) throw error;
    return { ok: false, step: "unverified", code: error.code };
  } finally {
    viewer.dispose();
  }
}
