// From whose own computers this device loads media directly (decision 0005,
// "Viewers and privacy" and "The relay"). A yes holds for one account at one storage node:
// when the account moves to another node, another operator would see this
// device's network address, so the app asks again.

import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";

/** The answers "always" of one account, each the id of an account and of its node (`keyOf`). */
export function storedNodes(storage: KeyValue | undefined): DeviceValue<readonly string[]> {
  return storedValue<readonly string[]>(storage, "whitespace.nodeChoices", (value) =>
    Array.isArray(value) ? value.filter((key: unknown) => typeof key === "string") : null,
  );
}

const keyOf = (account: string, provider: string) => `${account}/${provider}`;
const accountOf = (key: string) => key.split("/", 1)[0] ?? "";

/**
 * The answers of one reader. The storage owns those that say "always", and
 * each check reads it, so an answer in another tab counts here too. The
 * others last as long as this object: until a sign-out, a reload or the
 * end of a visitor's page. `own` is the reader's account, which chose its
 * own node and is not asked about it. Without a storage, as for a visitor,
 * nothing is remembered.
 */
export class NodeChoices {
  readonly #own: string | null;
  readonly #storage: AccountValue<readonly string[]> | null;
  readonly #listeners = new Set<() => void>();
  #once: readonly string[] = [];
  #accounts: readonly string[];

  constructor(own: string | null = null, storage: AccountValue<readonly string[]> | null = null) {
    this.#own = own;
    this.#storage = storage;
    this.#accounts = this.#read();
  }

  /** Whether an answer can hold beyond this session. */
  get remembers(): boolean {
    return this.#storage !== null;
  }

  /** The accounts with a yes, as of the last change here. */
  getSnapshot = (): readonly string[] => this.#accounts;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Whether `account` is the reader's, whose computer is their own choice. */
  isOwn(account: string): boolean {
    return account === this.#own;
  }

  allows(account: string, provider: string): boolean {
    return this.isOwn(account) || this.#keys().includes(keyOf(account, provider));
  }

  /** The person said yes, for good with `always` where the storage takes it. */
  allow(account: string, provider: string, always: boolean): void {
    const key = keyOf(account, provider);
    if (!(always && this.#storage?.write([...new Set([...this.#stored(), key])]))) {
      this.#once = [...this.#once, key];
    }
    this.#changed();
  }

  /** Takes every yes for `account` back. */
  forget(account: string): void {
    const others = (key: string) => accountOf(key) !== account;
    this.#once = this.#once.filter(others);
    this.#storage?.write(this.#stored().filter(others));
    this.#changed();
  }

  #stored = (): readonly string[] => this.#storage?.read() ?? [];
  #keys = (): readonly string[] => [...this.#stored(), ...this.#once];
  #read = (): readonly string[] => [...new Set(this.#keys().map(accountOf))];

  #changed(): void {
    this.#accounts = this.#read();
    for (const listener of this.#listeners) listener();
  }
}
