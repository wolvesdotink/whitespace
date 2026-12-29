// A device that is signed in lets a new one in (identity protocol section 22):
// both sides, over the box at the hub. The app shows the code, asks the person
// and opens the root key; everything between is here.

import { type ApiClient, type ApiError, ApiProblem, createApiClient } from "@whitespace/api-client";
import {
  type AccountRecord,
  type CreateAccountOptions,
  checkHubKey,
  checkSlotFree,
  type HubAnswer,
  notStated,
  storeEnrolled,
  transportOf,
} from "./account.ts";
import { fromBase64, toBase64Url } from "./bytes.ts";
import {
  type ApprovedDevice,
  type NewDevice,
  type OfferedDevice,
  type RootKey,
  type Session,
  type ShownApproval,
  systemClock,
  type UnconfirmedDevice,
  type UnixSeconds,
  unixSeconds,
  type WhitespaceCrypto,
} from "./core.ts";
import { pause, shaped } from "./directory.ts";
import { CryptoError, type ErrorCode } from "./errors.ts";
import { retryAfter } from "./publish.ts";

/** How long a box lasts, in seconds (identity protocol section 14). */
const LIFETIME = 600;
/** The seconds between two looks into the box, and the most after failures. */
const INTERVAL = 2;
const LONGEST = 30;
/** How often the person can type the six digits. */
const TRIES = 3;

/** Why nobody was let in. The new device stored nothing. */
export type NotApproved =
  /** `signal` was aborted. */
  | { readonly ok: false; readonly step: "stopped" }
  /** The person said no here. */
  | { readonly ok: false; readonly step: "refused" }
  /**
   * The text is no code for this side: `not_a_code`, `newer` for a code of a
   * later version of the app, or `same_side` if the other device wants the
   * same as this one.
   */
  | {
      readonly ok: false;
      readonly step: "code";
      readonly fault: "not_a_code" | "newer" | "same_side";
    }
  /** The other device gave up, or ten minutes have passed. A new code is needed. */
  | { readonly ok: false; readonly step: "ended" }
  /** Another device was faster with this code. */
  | { readonly ok: false; readonly step: "used" }
  /** The digits did not fit three times: perhaps another device photographed the code. */
  | { readonly ok: false; readonly step: "digits" }
  /** What the other device or the hub sent does not hold. `code` is what failed. */
  | { readonly ok: false; readonly step: "unverified"; readonly code: ErrorCode }
  /**
   * The hub refused a request, or its answer was none. What passes, such as a
   * lost connection or a busy hub, is tried again instead.
   */
  | { readonly ok: false; readonly step: "read"; readonly error: ApiError };

/** A code to show, for example with `WhitespaceCrypto.drawCode`. */
export interface ShownCode {
  /** Whoever reads it can take part, so it goes nowhere but on the screen. */
  readonly text: string;
  /** When it stops counting, by the clock of this device. */
  readonly until: UnixSeconds;
}

interface ApprovalOptions extends Omit<CreateAccountOptions, "store"> {
  /** The text of the code that this device scanned, or `null` to show one itself. */
  readonly code: string | null;
  /** Called with the code, if this device shows it. */
  readonly showCode: (code: ShownCode) => void;
  /** Ends the call, for example when the person leaves the page. */
  readonly signal: AbortSignal;
  /** Called with why a request is tried again, and with `null` once one got through. */
  readonly onTrouble?: (error: ApiError | null) => void;
  /** For tests: resolves after `ms` milliseconds or once `signal` aborts. */
  readonly pause?: typeof pause;
}

export interface SignInByApprovalOptions
  extends ApprovalOptions,
    Pick<CreateAccountOptions, "store"> {
  /** Called with the six digits to type on the other device, if this one scanned the code. */
  readonly showDigits: (digits: string) => void;
  /**
   * Asks the person whether this is their account. Whoever photographed the
   * code can answer with one of their own, so only a yes counts.
   */
  readonly confirm: (account: {
    readonly account: string;
    /** As the hub gives it, or `null` for an account without a profile. */
    readonly handle: string | null;
  }) => Promise<boolean>;
}

export type SignInByApprovalResult =
  | {
      readonly ok: true;
      /** The record, `finalized`. */
      readonly record: AccountRecord;
      readonly session: Session;
      /** A client that signs with `session`. */
      readonly client: ApiClient;
    }
  | NotApproved;

/**
 * Signs this device in with the help of one that is signed in.
 *
 * The keys are in memory alone until the person said that the account is
 * theirs. On a no, on any failure after the enrolment and when `signal`
 * aborts, the device signs out again. If the app ends in between, the hub
 * lists a device whose key nobody has.
 *
 * Throws `StoreOccupiedError` if the store holds a record.
 */
export async function signInByApproval(
  crypto: WhitespaceCrypto,
  options: SignInByApprovalOptions,
): Promise<SignInByApprovalResult> {
  checkHubKey(crypto, options.hubRootKey);
  await checkSlotFree(options.store);
  return ending(async () => {
    const { code, hubRootKey } = options;
    if (code !== null) checkSide(crypto, code, false);
    const device =
      code === null ? crypto.newDevice(hubRootKey) : crypto.scannedApproval(code, hubRootKey);
    let approved: ApprovedDevice;
    try {
      approved = await approvalOf(options, device);
    } finally {
      device.dispose();
    }
    return moveIn(crypto, options, approved);
  });
}

/** The new device's part in the box. */
async function approvalOf(
  options: SignInByApprovalOptions,
  device: NewDevice,
): Promise<ApprovedDevice> {
  const box = new Box(options, device.boxName);
  try {
    await box.put(1, device.offer);
    if (options.code === null) options.showCode({ text: device.code(), until: box.until });
    else options.showDigits(device.digits(await box.next(2)));
    const answer = await box.next(options.code === null ? 2 : 3);
    const approved = device.openAnswer(answer, box.now());
    box.empty();
    return approved;
  } catch (error: unknown) {
    // The box can be that of another device before this one wrote into it, and after `used`.
    if (box.written && !(error instanceof Ending && error.result.step === "used")) box.empty();
    throw error;
  }
}

/** Enrols the approved device, asks the person, and only then stores it. */
async function moveIn(
  crypto: WhitespaceCrypto,
  options: SignInByApprovalOptions,
  { account, rootKey, certificate, session }: ApprovedDevice,
): Promise<SignInByApprovalResult> {
  const clock = options.clock ?? systemClock;
  const { signal } = options;
  const path = { account: session.accountText };
  const hub = createApiClient({
    baseUrl: options.baseUrl,
    signer: session.signer(clock),
    allowCleartextSigning: options.allowCleartextSigning === true,
    ...transportOf(options),
  });
  let sent = false;
  try {
    const not = await notStated(crypto, options, account, rootKey, (request) =>
      patiently(options, null, request),
    );
    if (not?.step === "lookup") throw refusedBy(not.error);
    if (not !== null) {
      const { step } = not;
      throw unverified(step === "unverified" ? not.code : `root_key_${step}`);
    }
    const body = session.addDeviceBody(certificate, rootKey, clock());
    const enrolled = await patiently(options, null, () => {
      sent = true;
      return hub.post("/identity/accounts/{account}/certificates", { path, body, signal });
    });
    if (!enrolled.ok) throw refusedBy(enrolled.error);
    const profile = await patiently(options, null, () => hub.get("/profiles/me", { signal }));
    if (!profile.ok && !isProblem(profile.error, "profile_not_found")) {
      throw refusedBy(profile.error);
    }
    const handle: unknown = profile.ok ? shaped(() => profile.data.handle) : null;
    if (handle !== null && typeof handle !== "string") throw unverified("malformed");
    const own = await unlessStopped(signal, () =>
      options.confirm({ account: path.account, handle }),
    );
    if (!own) throw new Ending({ ok: false, step: "refused" });
    const record = await storeEnrolled(options.store, session, rootKey);
    return { ok: true, record, session, client: hub };
  } catch (error: unknown) {
    // One try, also when the hub cannot be reached: the key goes in any case.
    try {
      if (sent) {
        const { body } = session.signOut(clock());
        await hub.post("/identity/accounts/{account}/sign-outs", { path, body });
      }
    } finally {
      session.dispose();
    }
    throw error;
  }
}

export interface ApproveDeviceOptions extends ApprovalOptions {
  /** The account that this device is signed in to. */
  readonly account: Uint8Array;
  /**
   * Asks for the six digits that the new device shows, if this one shows the
   * code. `again` once others did not fit. `null` if the person gave up.
   */
  readonly askDigits: (again: boolean) => Promise<string | null>;
  /**
   * Asks the person whether to sign in a new device that can do all that they
   * can, and opens the root key with their touch. `null` on a no. The call
   * disposes of the key.
   */
  readonly openRootKey: () => Promise<RootKey | null>;
}

/**
 * Lets a new device in from this one, which is signed in. After `ok` the new
 * device has the certificate, and asks its person whose account it is.
 */
export async function approveDevice(
  crypto: WhitespaceCrypto,
  options: ApproveDeviceOptions,
): Promise<{ readonly ok: true } | NotApproved> {
  checkHubKey(crypto, options.hubRootKey);
  return ending(async () => {
    const { code, signal } = options;
    const shown = code === null ? crypto.showApproval(options.hubRootKey, clockOf(options)) : null;
    const box = new Box(
      options,
      shown === null ? checkSide(crypto, code ?? "", true) : shown.boxName,
    );
    let device: OfferedDevice | null = null;
    try {
      if (shown === null) {
        const offer = await box.next(1);
        device = crypto.offeredDevice(code ?? "", offer, options.hubRootKey);
      } else {
        if (signal.aborted) throw new Ending({ ok: false, step: "stopped" });
        options.showCode({ text: shown.code(), until: box.until });
        const taken = takeOffer(shown, await box.next(1, true));
        try {
          await box.put(2, taken.nonce);
          device = await confirmed(options, taken.confirm.bind(taken));
        } finally {
          taken.dispose();
        }
      }
      const rootKey = await unlessStopped(
        signal,
        () => options.openRootKey(),
        (late) => late?.dispose(),
      );
      if (rootKey === null) throw new Ending({ ok: false, step: "refused" });
      let answer: Uint8Array;
      try {
        answer = device.approve(rootKey, options.account, box.now());
      } finally {
        rootKey.dispose();
      }
      await box.put(shown === null ? 2 : 3, answer);
      return { ok: true };
    } catch (error: unknown) {
      // The new device need not wait for its time to pass. After `used` the box
      // holds what another device answered.
      if (!(error instanceof Ending && error.result.step === "used")) box.empty();
      throw error;
    } finally {
      device?.dispose();
      shown?.dispose();
    }
  });
}

/** The one offer that a shown code takes, which `ended` once its ten minutes are over. */
function takeOffer(shown: ShownApproval, offer: Uint8Array): UnconfirmedDevice {
  try {
    return shown.takeOffer(offer);
  } catch (error: unknown) {
    if (!(error instanceof CryptoError && error.code === "expired")) throw error;
    throw new Ending({ ok: false, step: "ended" });
  }
}

/** The device whose digits the person types. */
async function confirmed(
  { askDigits, signal }: ApproveDeviceOptions,
  confirm: (digits: string) => OfferedDevice,
): Promise<OfferedDevice> {
  for (let tried = 0; tried < TRIES; tried++) {
    const digits = await unlessStopped(signal, () => askDigits(tried > 0));
    if (digits === null) throw new Ending({ ok: false, step: "refused" });
    try {
      return confirm(digits);
    } catch (error: unknown) {
      if (!(error instanceof CryptoError && error.code === "hash_mismatch")) throw error;
    }
  }
  throw new Ending({ ok: false, step: "digits" });
}

/** The name of the box of a scanned code, which a new device shows or not. */
function checkSide(crypto: WhitespaceCrypto, code: string, byNewDevice: boolean): string {
  const wrong = (fault: "not_a_code" | "newer" | "same_side") =>
    new Ending({ ok: false, step: "code", fault });
  try {
    const { boxName, shownByNewDevice } = crypto.readApprovalCode(code);
    if (shownByNewDevice === byNewDevice) return boxName;
  } catch (error: unknown) {
    if (!(error instanceof CryptoError)) throw error;
    throw wrong(error.code === "unknown_version" ? "newer" : "not_a_code");
  }
  throw wrong("same_side");
}

/** Ends a call with `result`. */
class Ending extends Error {
  readonly result: NotApproved;

  constructor(result: NotApproved) {
    super("the approval ended");
    this.result = result;
  }
}

const refusedBy = (error: ApiError) => new Ending({ ok: false, step: "read", error });
const unverified = (code: ErrorCode) => new Ending({ ok: false, step: "unverified", code });

/** The result of `run`, or that of the `Ending` or the failed check in it. */
async function ending<T>(run: () => Promise<T>): Promise<T | NotApproved> {
  try {
    return await run();
  } catch (error: unknown) {
    if (error instanceof Ending) return error.result;
    if (error instanceof CryptoError) return unverified(error.code).result;
    throw error;
  }
}

const isProblem = (error: ApiError, ...codes: string[]): boolean =>
  error instanceof ApiProblem && codes.some((code) => error.is(code));

const clockOf = (options: ApprovalOptions) => options.clock ?? systemClock;

/**
 * What `ask` resolves to, or the end once `signal` aborts, also if both came
 * together. An answer that nobody takes any more goes to `drop`.
 */
async function unlessStopped<T>(
  signal: AbortSignal,
  ask: () => Promise<T>,
  drop: (late: T) => void = () => {},
): Promise<T> {
  const left = new Ending({ ok: false, step: "stopped" });
  if (signal.aborted) throw left;
  let stop = () => {};
  const stopped = new Promise<never>((_, reject) => {
    stop = () => reject(left);
    signal.addEventListener("abort", stop);
  });
  const asked = ask();
  try {
    const answer = await Promise.race([stopped, asked]);
    if (signal.aborted) throw left;
    return answer;
  } catch (error: unknown) {
    if (error === left) asked.then(drop).catch(() => {});
    throw error;
  } finally {
    signal.removeEventListener("abort", stop);
  }
}

/** The seconds after which a request is worth another try, or `null` if it is not. */
function waitOf(error: ApiError): number | null {
  switch (error.kind) {
    case "network":
      return 0;
    case "problem":
    case "response":
      if (error.status !== 429 && error.status < 500) return null;
      return retryAfter(error.read().headers);
    case "redirect":
    case "signature":
    case "request":
      return null;
  }
}

/**
 * Sends `request` until the hub answers it, ever more slowly and never sooner
 * than the hub asks for. Ends at `until`, or when the signal aborts.
 */
async function patiently<T extends HubAnswer>(
  options: ApprovalOptions,
  until: UnixSeconds | null,
  request: () => Promise<T>,
): Promise<T> {
  const { signal, onTrouble } = options;
  const left = () => (until === null ? Infinity : until - clockOf(options)());
  const goOn = () => {
    if (signal.aborted) throw new Ending({ ok: false, step: "stopped" });
  };
  for (let wait = INTERVAL; ; wait = Math.min(wait * 2, LONGEST)) {
    goOn();
    if (left() <= 0) throw new Ending({ ok: false, step: "ended" });
    const answer = await request();
    const least = answer.ok ? null : waitOf(answer.error);
    // A refusal goes on to who asked, who knows whose box it is.
    if (answer.ok || least !== null) goOn();
    if (answer.ok || least === null) {
      onTrouble?.(null);
      return answer;
    }
    onTrouble?.(answer.error);
    const seconds = Math.min(Math.max(wait, least), Math.max(left(), 0));
    await (options.pause ?? pause)(1000 * seconds, signal);
  }
}

/** The box at the hub, which one device made at the earliest when this object was made. */
class Box {
  /** When its time is over, by the clock of this device. */
  readonly until: UnixSeconds;
  /** Whether a message of this device may have reached it. */
  written = false;
  readonly #options: ApprovalOptions;
  readonly #name: string;
  readonly #hub: ApiClient;

  constructor(options: ApprovalOptions, name: string) {
    this.#options = options;
    this.#name = name;
    this.#hub = createApiClient({ baseUrl: options.baseUrl, ...transportOf(options) });
    this.until = unixSeconds(this.now() + LIFETIME);
  }

  now(): UnixSeconds {
    return clockOf(this.#options)();
  }

  /** Puts `message` into place `number`. The hub takes the same one twice. */
  async put(number: number, message: Uint8Array): Promise<void> {
    const { signal } = this.#options;
    const path = { name: this.#name, number };
    const body = { message: toBase64Url(message) };
    const answer = await patiently(this.#options, this.until, () => {
      this.written = true;
      return this.#hub.put("/identity/approval-boxes/{name}/messages/{number}", {
        path,
        body,
        signal,
      });
    });
    if (answer.ok) return;
    if (isProblem(answer.error, "approval_used")) throw new Ending({ ok: false, step: "used" });
    throw this.#refused(answer.error);
  }

  /**
   * Waits for the message in place `number`. A box that is not there ends the
   * wait, unless the other device has yet to make it (`toCome`).
   */
  async next(number: number, toCome = false): Promise<Uint8Array> {
    const { signal } = this.#options;
    const path = { name: this.#name };
    for (;;) {
      const answer = await patiently(this.#options, this.until, () =>
        this.#hub.get("/identity/approval-boxes/{name}", { path, signal, cache: "reload" }),
      );
      const message = answer.ok ? shaped(() => answer.data.messages[number - 1]) : undefined;
      if (message !== undefined) return shaped(() => fromBase64(message));
      if (!answer.ok && !(toCome && isProblem(answer.error, "approval_not_found"))) {
        throw this.#refused(answer.error);
      }
      await (this.#options.pause ?? pause)(1000 * INTERVAL, signal);
    }
  }

  /** Empties the box, which tells a device that still waits. One try, and nobody waits for it. */
  empty(): void {
    void this.#hub.delete("/identity/approval-boxes/{name}", { path: { name: this.#name } });
  }

  #refused(error: ApiError): Ending {
    return isProblem(error, "approval_not_found")
      ? new Ending({ ok: false, step: "ended" })
      : refusedBy(error);
  }
}
