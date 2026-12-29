// Gives the account on this device a passkey, one press at a time. Where the
// person stands follows from the hub's list of passkeys and from the root key
// that the device holds until a passkey opened the account. Only what one
// press leaves for the next is kept here, in memory.
//
// A password manager keeps one passkey for each account, and a new one takes
// the place of the old. So the root key leaves this device only in a press
// that used the passkey itself, and one tab at a time is at this page, for as
// long as it is open. A press opens the sheet at once, over the list that the
// page read when it opened: Safari refuses a sheet that comes after an answer of
// the hub. Another device, or the page of the passkeys in another tab, can
// still change that list. Then the hub refuses the next one with
// `broken_chain`, and the page reads it again.
//
// The settings can put a key file on the list first (`AddKeyFile`). If the app
// ended before the file opened the account, the next start asks for it here.

import type { ApiError } from "@whitespace/api-client";
import type { NewOpeners, OpenedKeyFile, OpenerInfo, WhitespaceCrypto } from "@whitespace/crypto";
import type { OpenedPasskey, PasskeyQuestion, Passkeys } from "@whitespace/crypto/passkey";
import { toCheck, type WaySaved } from "../passkeys/passkeys";
import type { Outcome } from "./controller";
import { deviceName } from "./deviceName";
import type { CryptoCore, OneTab } from "./environment-types";
import {
  isNamed,
  type Problem,
  problemOfOpeners,
  problemOfOwnKey,
  problemOfPasskey,
  problemWith,
} from "./problems";

/** What the next press does, or how it ended. */
export type SetupStep =
  /** Makes a passkey: the hub knows none of this account. */
  | "save"
  /** Uses the new passkey, whose provider gives its secret only then. */
  | "use"
  /** Sends the signed list again: the hub has not confirmed the passkey. */
  | "send"
  /** Uses a passkey that the hub knows, to see that it opens the account. */
  | "check"
  /** Chooses a key file that the hub knows, for the same: it knows no passkey that this device can use. */
  | "file"
  /** The hub has the passkey. This device keeps the root key until it was used, at the next start. */
  | "saved"
  /** This device holds no root key any more: the passkey or the file opened the account, or another tab ended the setup. */
  | "kept";

export interface SetupState {
  readonly step: SetupStep;
  /** Why the last press did not get further. */
  readonly problem: Problem | null;
  /** Whether another passkey can help, and `save` may be pressed for it. */
  readonly another: boolean;
}

type Settings = Parameters<CryptoCore["readOpeners"]>[1];

/**
 * `provePasskey`, or `changed` where another tab wrote the account record during
 * the proof. This device keeps the root key then, and the person checks again:
 * what the other tab did can have taken this way in off the account.
 */
async function prove(
  { core, crypto, settings }: Pick<SetupParts, "core" | "crypto" | "settings">,
  passkey: OpenedPasskey | OpenedKeyFile,
) {
  try {
    return await core.provePasskey(crypto, { ...settings, passkey });
  } catch (error: unknown) {
    if (!isNamed(error, "AccountRecordChangedError")) throw error;
    return { ok: false, step: "changed" } as const;
  }
}

/**
 * Lets `file` open the hub's copy of the root key, and then takes the root key
 * off this device. After anything else than a yes the device keeps it.
 */
export async function proveKeyFile(
  parts: Pick<SetupParts, "core" | "crypto" | "settings">,
  file: OpenedKeyFile,
): Promise<Outcome<null>> {
  const proven = await prove(parts, file);
  // Without a root key here, another tab saw something open the account first.
  if (proven.ok || proven.step === "no_root_key") return { ok: true, value: null };
  if (proven.step === "changed") return { ok: false, problem: problemOfCheck(proven) };
  return { ok: false, problem: problemWith(file, problemOfOwnKey(proven)) };
}

export interface SetupParts {
  readonly core: CryptoCore;
  readonly crypto: WhitespaceCrypto;
  readonly settings: Settings;
  /** None on a device that can use none, which has only a key file to check. */
  readonly passkeys: Passkeys | undefined;
  readonly oneTab: OneTab;
  /** The account id. */
  readonly account: Uint8Array;
  /** The account's handle, or `null` before it has one. */
  readonly handle: () => Promise<Outcome<string | null>>;
  /** Hears `wayIn` of the list that this setup goes by. */
  readonly onListed: (way: WaySaved | null) => void;
  /** Hears what the list holds that the hub took from here. */
  readonly onStored: (openers: readonly OpenerInfo[]) => void;
}

export class PasskeySetup {
  readonly #parts: SetupParts;
  #handle = "";
  /** The hub's list, as this device verified it last or as the hub took it from here. */
  #openers: readonly OpenerInfo[] = [];
  #before: string | null = null;
  /** The ids of those that were used and did not open the account. A new passkey takes their place. */
  readonly #dead = new Set<string>();
  #made: Uint8Array | null = null;
  /** The signed list with the new passkey, and who is on it, until the hub takes it. */
  #signed: { readonly list: NewOpeners; readonly openers: readonly OpenerInfo[] } | null = null;
  /** The hub took a list of this run. An answer that does not fit it is wrong, and not the passkey. */
  #stored = false;
  /** Lets the other tabs in again, while this one keeps them away. */
  #unlock: (() => void) | null = null;
  #asked: ReturnType<OneTab> | null = null;
  /** The list was read or stored since the other tabs are kept away. */
  #isRead = false;
  #isOpen = false;
  #running = 0;

  constructor(parts: SetupParts) {
    this.#parts = parts;
  }

  /** The system's question that a press opens. */
  get question(): PasskeyQuestion | undefined {
    return this.#parts.passkeys?.question;
  }

  /**
   * Reads where the person stands as the page opens, or `null` where only the
   * words are left: the account has no handle yet to name a passkey by, or this
   * device can use none and learned of no key file. Until `leave`, no other tab can.
   */
  async read(): Promise<Outcome<SetupState | null>> {
    const read = await this.#alone(() => this.#read());
    if (!read?.ok && this.#parts.passkeys === undefined) return { ok: true, value: null };
    return read ?? { ok: false, problem: { kind: "passkey", why: "other_tab" } };
  }

  /** The page closed, and with it the question that is open. What runs still ends before another tab can begin. */
  leave(): void {
    this.question?.close();
    this.#isOpen = false;
    this.#free();
  }

  async #alone<T>(run: () => Promise<T>): Promise<T | null> {
    this.#isOpen = true;
    this.#running += 1;
    try {
      if (this.#unlock === null) {
        this.#asked ??= this.#parts.oneTab();
        this.#unlock = await this.#asked.finally(() => {
          this.#asked = null;
        });
      }
      return this.#unlock === null ? null : await run();
    } finally {
      this.#running -= 1;
      this.#free();
    }
  }

  #free(): void {
    if (this.#isOpen || this.#running > 0) return;
    this.#unlock?.();
    this.#unlock = null;
    this.#isRead = false;
  }

  async #read(): Promise<Outcome<SetupState | null>> {
    if (this.#signed !== null) return done("send");
    if (this.#made !== null) return done("use");
    const [handle, read] = await Promise.all([this.#parts.handle(), this.#readList()]);
    if (!handle.ok) return handle;
    if (!read.ok) return { ok: false, problem: problemOfCheck(read) };
    if (!read.holdsRootKey) return done("kept");
    const start = this.#start();
    if (handle.value === null) return { ok: true, value: null };
    if (this.#parts.passkeys === undefined && start !== "file") return { ok: true, value: null };
    this.#handle = handle.value;
    return done(start);
  }

  /** What somebody can do who holds no new passkey: the hub knows one, only a key file, or neither. */
  #start(): "save" | "check" | "file" {
    if (this.#openers.length === 0) return "save";
    const way = toCheck(this.#openers, this.#parts.passkeys !== undefined);
    return way === "keyFile" ? "file" : "check";
  }

  /** What of the hub's list `openers` this device can check, without those that it saw fail. */
  wayIn(openers: readonly OpenerInfo[]): WaySaved | null {
    const { core, passkeys } = this.#parts;
    const left = openers.filter(({ id }) => !this.#dead.has(core.toHex(id)));
    return toCheck(left, passkeys !== undefined);
  }

  /** Checks the key file that the person chose, and wipes it. Without one it says why there is none. */
  async file(chosen: Outcome<OpenedKeyFile>): Promise<SetupState> {
    if (!chosen.ok) return this.#at("file", chosen.problem);
    try {
      const next = await this.#alone(async () => {
        const proven = await proveKeyFile(this.#parts, chosen.value);
        return proven.ok ? this.#at("kept") : this.#at("file", proven.problem);
      });
      return next ?? this.#at("file", { kind: "passkey", why: "other_tab" });
    } finally {
      chosen.value.secret.fill(0);
    }
  }

  /** Does what `step` says. After `read` the system's sheet opens before anything is asked of the hub. */
  async press(step: "save" | "use" | "send" | "check"): Promise<SetupState> {
    const next = await this.#alone(() => this.#press(step));
    return next ?? this.#at(step, { kind: "passkey", why: "other_tab" });
  }

  #press(step: "save" | "use" | "send" | "check"): Promise<SetupState> {
    switch (step) {
      case "save":
        return this.#save();
      case "use":
        return this.#use();
      case "send":
        return this.#send(null);
      case "check":
        return this.#check();
    }
  }

  #at(step: SetupStep, problem: Problem | null = null): SetupState {
    // Before the hub has a list of this run, nothing hangs on the passkey that
    // was made. After it, a new one would take the place of one that works.
    const free = step === "use" || (step === "check" && !this.#stored);
    // The hub has a file, so a passkey takes the place of nothing.
    const beside = step === "file" && problem !== null && this.#parts.passkeys !== undefined;
    return { step, problem, another: beside || (free && helpsAnother(problem)) };
  }

  /** Where `step` stands after `result`. */
  #failed(step: SetupStep, result: Failure): SetupState {
    return result.step === "no_root_key"
      ? this.#at("kept")
      : this.#at(step, problemOfCheck(result));
  }

  /** Reads the hub's list, which is never an older one than this browser has seen. */
  async #readList() {
    const { core, crypto, settings } = this.#parts;
    const read = await core.readOpeners(crypto, settings);
    if (read.ok) {
      this.#openers = read.openers;
      this.#before = read.list;
      this.#isRead = true;
      this.#tell();
    }
    return read;
  }

  /**
   * Where the person stands if the hub's list is not the one that this setup
   * goes by, otherwise `null`. Another tab can have changed it before this one
   * kept the others away, and somebody with another passkey at any time.
   */
  async #moved(step: SetupStep): Promise<SetupState | null> {
    if (this.#isRead) return null;
    const before = this.#before;
    const read = await this.#readList();
    if (!read.ok) return this.#failed(step, read);
    if (!read.holdsRootKey) return this.#at("kept");
    if (read.list === before) return null;
    this.#made = null;
    return this.#at(this.#start());
  }

  /**
   * Where the person stands after a sheet that gave no passkey. The list can
   * have another one by now, and asking for the old one again finds nothing.
   */
  async #unopened(step: "use" | "check", problem: Problem): Promise<SetupState> {
    this.#isRead = false;
    return (await this.#moved(step)) ?? this.#at(step, problem);
  }

  #tell(): void {
    this.#parts.onListed(this.wayIn(this.#openers));
  }

  async #save(): Promise<SetupState> {
    const { core, account, passkeys } = this.#parts;
    const step = this.#start();
    if (this.#stored) return this.#at(step);
    const moved = await this.#moved(step);
    if (moved !== null) return moved;
    const made = await (passkeys?.create({
      account,
      name: this.#handle,
      existing: this.#openers
        .filter(({ id }) => !this.#dead.has(core.toHex(id)))
        .flatMap(({ credentialId }) => credentialId ?? []),
    }) ?? NO_PASSKEYS);
    if (!made.ok) {
      const before = made.reason === "already_there" ? "check" : this.#made === null ? step : "use";
      return this.#at(before, problemOfPasskey(made));
    }
    this.#made = made.id;
    return made.secret === null ? this.#use() : this.#sign(made.id, made.secret, null);
  }

  async #use(): Promise<SetupState> {
    if (this.#made === null) return this.#at(this.#start());
    const used = await (this.#parts.passkeys?.open([this.#made]) ?? NO_PASSKEYS);
    if (used.ok) return this.#sign(used.id, used.secret.slice(), used);
    if (used.reason !== "no_secret" && used.reason !== "unsupported") {
      return this.#unopened("use", problemOfPasskey(used));
    }
    // No other press gets a secret out of this one.
    this.#made = null;
    return this.#at(this.#start(), problemOfPasskey(used));
  }

  /** Puts the new passkey on the list. `used` is the passkey if its secret came from its use. */
  async #sign(id: Uint8Array, secret: Uint8Array, used: OpenedPasskey | null): Promise<SetupState> {
    const { core, crypto, settings, account } = this.#parts;
    try {
      const signed = await core.signPasskey(crypto, {
        ...settings,
        passkey: { id, account, secret },
        name: deviceName(),
        before: this.#before,
        replaces: [...this.#dead],
      });
      if (!signed.ok) return this.#failed("use", signed);
      this.#made = null;
      this.#signed = signed;
      return await this.#send(used);
    } finally {
      used?.secret.fill(0);
    }
  }

  async #send(used: OpenedPasskey | null): Promise<SetupState> {
    if (this.#signed === null) return this.#at(this.#start());
    const { core, crypto, settings } = this.#parts;
    const { list, openers } = this.#signed;
    const sent = await core.sendOpeners(crypto, { ...settings, list });
    if (!sent.ok) {
      if (sent.step === "read" && isBehind(sent.error)) return this.#again();
      return this.#failed("send", sent);
    }
    this.#signed = null;
    this.#openers = openers;
    this.#before = list.openers;
    this.#stored = true;
    this.#isRead = true;
    this.#dead.clear();
    this.#parts.onListed("passkey");
    this.#parts.onStored(openers);
    return used === null ? this.#at("saved") : this.#prove(used);
  }

  /** The hub took another list in the meantime, so this one never counts. */
  async #again(): Promise<SetupState> {
    this.#signed = null;
    const read = await this.#read();
    if (!read.ok) return this.#at(this.#start(), read.problem);
    return read.value ?? this.#at(this.#start());
  }

  async #check(): Promise<SetupState> {
    const ids = this.#openers.flatMap(({ credentialId }) => credentialId ?? []);
    const used = await (this.#parts.passkeys?.open(ids) ?? NO_PASSKEYS);
    return used.ok ? this.#prove(used) : this.#unopened("check", problemOfPasskey(used));
  }

  async #prove(used: OpenedPasskey): Promise<SetupState> {
    const { core } = this.#parts;
    const proven = await prove(this.#parts, used);
    if (proven.ok) return this.#at("kept");
    // The hub confirmed it a moment ago, so it is the answer that is wrong and
    // not the passkey. Nobody makes another one over it.
    if (proven.step === "closed" && this.#stored) {
      return this.#at("check", { kind: "passkey", why: "not_fitting" });
    }
    if (proven.step === "closed") {
      for (const { id, credentialId } of this.#openers) {
        if (credentialId !== null && same(credentialId, used.id)) this.#dead.add(core.toHex(id));
      }
      this.#tell();
    }
    return this.#failed("check", proven);
  }
}

export const NO_PASSKEYS = { ok: false, reason: "unsupported" } as const;

const done = (step: SetupStep) =>
  ({ ok: true, value: { step, problem: null, another: false } }) as const;

/** Whether another passkey can help after `problem` with the one that is there. */
const helpsAnother = (problem: Problem | null) =>
  problem?.kind === "passkey" &&
  problem.why !== "not_fitting" &&
  problem.why !== "already_there" &&
  problem.why !== "other_tab";

const same = (a: Uint8Array, b: Uint8Array) =>
  a.length === b.length && a.every((byte, i) => byte === b[i]);

const isBehind = (error: ApiError) => error.kind === "problem" && error.is("broken_chain");

/** What kept the crypto package from the next step, on a device that is signed in. */
type Failure = Exclude<
  Awaited<ReturnType<typeof prove | CryptoCore["signPasskey" | "readOpeners"]>>,
  { readonly ok: true }
>;

function problemOfCheck(result: Failure): Problem {
  switch (result.step) {
    case "read":
      return problemOfOpeners(result.error);
    case "unverified":
      return { kind: "passkey", why: "not_fitting" };
    case "closed":
      return { kind: "passkey", why: "not_opening" };
    case "other_account":
      return { kind: "passkey", why: "other_account" };
    case "changed":
      return { kind: "passkey", why: "other_tab" };
    case "no_root_key":
    case "not_signed_in":
      return { kind: "unexpected" };
  }
}
