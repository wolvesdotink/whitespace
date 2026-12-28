// Gives the account on this device a passkey, one press at a time. Where the
// person stands follows from the hub's list of passkeys and from the root key
// that the device holds until a passkey opened the account. Only what one
// press leaves for the next is kept here, in memory.

import type { ApiError } from "@whitespace/api-client";
import type { NewOpeners, OwnOpener, WhitespaceCrypto } from "@whitespace/crypto";
import type { OpenedPasskey, Passkeys } from "@whitespace/crypto/passkey";
import type { Outcome } from "./controller";
import { deviceName } from "./deviceName";
import type { CryptoCore } from "./environment-types";
import { type Problem, problemOf, problemOfPasskey } from "./problems";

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
  /** The hub has the passkey. This device keeps the root key until it was used, at the next start. */
  | "saved"
  /** The passkey opened the account, and this device holds no root key any more. */
  | "kept";

export interface SetupState {
  readonly step: SetupStep;
  /** Why the last press did not get further. */
  readonly problem: Problem | null;
}

type Settings = Parameters<CryptoCore["readOpeners"]>[1];

export interface SetupParts {
  readonly core: CryptoCore;
  readonly crypto: WhitespaceCrypto;
  readonly settings: Settings;
  readonly passkeys: Passkeys;
  /** The account id. */
  readonly account: Uint8Array;
  /** The account's handle, or `null` before it has one. */
  readonly handle: () => Promise<Outcome<string | null>>;
  /** Hears whether the hub has a passkey of the account that nobody saw fail. */
  readonly onListed: (listed: boolean) => void;
}

export class PasskeySetup {
  readonly #parts: SetupParts;
  #handle = "";
  /** The hub's list, as this device verified it last. */
  #openers: readonly OwnOpener[] = [];
  #before: string | null = null;
  /** The ids of those that were used and did not open the account. A new passkey takes their place. */
  readonly #dead = new Set<string>();
  #made: Uint8Array | null = null;
  #list: NewOpeners | null = null;
  /** The hub confirmed a list of this run, so a hub that has none now is wrong. */
  #stored = false;

  constructor(parts: SetupParts) {
    this.#parts = parts;
  }

  /** Reads where the person stands, or `null` while the account has no handle to name a passkey by. */
  async read(): Promise<Outcome<SetupState | null>> {
    if (this.#list !== null) return done("send");
    if (this.#made !== null) return done("use");
    const { core, crypto, settings } = this.#parts;
    const [handle, read] = await Promise.all([
      this.#parts.handle(),
      core.readOpeners(crypto, settings),
    ]);
    if (!handle.ok) return handle;
    if (!read.ok) return { ok: false, problem: problemOfCheck(read) };
    if (handle.value === null) return { ok: true, value: null };
    this.#handle = handle.value;
    if (this.#stored && read.openers.length === 0) {
      return { ok: false, problem: { kind: "passkey", why: "not_fitting" } };
    }
    this.#openers = read.openers;
    this.#before = read.list;
    this.#tell();
    return done(read.openers.length === 0 ? "save" : "check");
  }

  /** Does what `step` says. The system's sheet opens before anything is asked of the hub. */
  async press(step: "save" | "use" | "send" | "check"): Promise<SetupState> {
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

  #tell(): void {
    const { core, onListed } = this.#parts;
    onListed(this.#openers.some(({ id }) => !this.#dead.has(core.toHex(id))));
  }

  async #save(): Promise<SetupState> {
    const { core, account, passkeys } = this.#parts;
    const made = await passkeys.create({
      account,
      name: this.#handle,
      existing: this.#openers
        .filter(({ id }) => !this.#dead.has(core.toHex(id)))
        .flatMap(({ credentialId }) => credentialId ?? []),
    });
    if (!made.ok) {
      return at(made.reason === "already_there" ? "check" : "save", problemOfPasskey(made));
    }
    this.#made = made.id;
    return made.secret === null ? this.#use() : this.#sign(made.id, made.secret, null);
  }

  async #use(): Promise<SetupState> {
    if (this.#made === null) return at("save");
    const used = await this.#parts.passkeys.open([this.#made]);
    if (used.ok) return this.#sign(used.id, used.secret.slice(), used);
    if (used.reason !== "no_secret" && used.reason !== "unsupported") {
      return at("use", problemOfPasskey(used));
    }
    // No other press gets a secret out of this one.
    this.#made = null;
    return at("save", problemOfPasskey(used));
  }

  /** Puts the new passkey on the list. `used` is the passkey if its secret came from its use. */
  async #sign(id: Uint8Array, secret: Uint8Array, used: OpenedPasskey | null): Promise<SetupState> {
    const { core, crypto, settings, account } = this.#parts;
    const signed = await core.signPasskey(crypto, {
      ...settings,
      passkey: { id, account, secret },
      name: deviceName(),
      before: this.#before,
      replaces: [...this.#dead],
    });
    if (!signed.ok) {
      used?.secret.fill(0);
      return at("use", problemOfCheck(signed));
    }
    this.#made = null;
    this.#list = signed.list;
    return this.#send(used);
  }

  async #send(used: OpenedPasskey | null): Promise<SetupState> {
    if (this.#list === null) return at("save");
    const { core, crypto, settings } = this.#parts;
    const sent = await core.sendOpeners(crypto, { ...settings, list: this.#list });
    if (!sent.ok) {
      used?.secret.fill(0);
      if (sent.step === "read" && isBehind(sent.error)) return this.#again();
      return at("send", problemOfCheck(sent));
    }
    this.#list = null;
    this.#stored = true;
    this.#dead.clear();
    this.#parts.onListed(true);
    return used === null ? at("saved") : this.#prove(used);
  }

  /** The hub took another list in the meantime, so this one never counts. */
  async #again(): Promise<SetupState> {
    this.#list = null;
    const read = await this.read();
    if (!read.ok) return at("save", read.problem);
    return read.value ?? at("save");
  }

  async #check(): Promise<SetupState> {
    const ids = this.#openers.flatMap(({ credentialId }) => credentialId ?? []);
    const used = await this.#parts.passkeys.open(ids);
    return used.ok ? this.#prove(used) : at("check", problemOfPasskey(used));
  }

  async #prove(used: OpenedPasskey): Promise<SetupState> {
    const { core, crypto, settings } = this.#parts;
    const proven = await core.provePasskey(crypto, { ...settings, passkey: used });
    if (proven.ok) return at("kept");
    // The hub confirmed it a moment ago, so it is the answer that is wrong and
    // not the passkey. Nobody makes another one over it.
    if (proven.step === "closed" && this.#stored) {
      return at("check", { kind: "passkey", why: "not_fitting" });
    }
    if (proven.step === "closed") {
      for (const { id, credentialId } of this.#openers) {
        if (credentialId !== null && same(credentialId, used.id)) this.#dead.add(core.toHex(id));
      }
      this.#tell();
    }
    return at("check", problemOfCheck(proven));
  }
}

const at = (step: SetupStep, problem: Problem | null = null): SetupState => ({
  step,
  problem,
});

const done = (step: SetupStep) => ({ ok: true, value: at(step) }) as const;

const same = (a: Uint8Array, b: Uint8Array) =>
  a.length === b.length && a.every((byte, i) => byte === b[i]);

const isBehind = (error: ApiError) => error.kind === "problem" && error.is("broken_chain");

/** What kept the crypto package from the next step, on a device that is signed in. */
function problemOfCheck(
  result: Exclude<
    Awaited<ReturnType<CryptoCore["provePasskey" | "signPasskey" | "readOpeners"]>>,
    { readonly ok: true }
  >,
): Problem {
  switch (result.step) {
    case "read":
      return problemOf(result.error, "signed");
    case "unverified":
      return { kind: "passkey", why: "not_fitting" };
    case "closed":
      return { kind: "passkey", why: "not_opening" };
    case "other_account":
      return { kind: "passkey", why: "other_account" };
    case "no_root_key":
    case "not_signed_in":
      return { kind: "unexpected" };
  }
}
