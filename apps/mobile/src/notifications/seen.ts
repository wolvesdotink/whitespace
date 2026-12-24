// The highest notification id this device showed the signed-in account, of
// its own list and of the one of each organisation it acts for, and
// nothing else: no time, no count. The hub keeps no record of what a person
// read (notifications README, "Decisions"), so whether something is new is
// worked out here, from this id and the hub's answer to `newer_than`.

import type { Outcome } from "../session/controller";
import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";

/** The highest notification id one account was shown on this device, of one list. */
export type SeenStorage = AccountValue<number>;
export type DeviceSeen = DeviceValue<number> & {
  /** The id in the list of `organisation`, as `account` was shown it. */
  readonly ofOrganisation: (account: string, organisation: string) => SeenStorage;
};

/** The remembered ids in `storage`. Without one, or where it fails, nothing is remembered. */
export function storedSeen(storage: KeyValue | undefined): DeviceSeen {
  const own = storedValue(storage, "whitespace.seenNotification", (value) =>
    typeof value === "number" ? value : null,
  );
  const ofOrganisations = storedValue(storage, "whitespace.seenOfOrganisations", idsIn);
  return {
    of: own.of,
    ofOrganisation: (account, organisation) => {
      const { read, write } = ofOrganisations.of(account);
      const put = (id?: number) => write({ ...read(), [organisation]: id });
      return { read: () => read()?.[organisation] ?? null, write: put, clear: () => void put() };
    },
    clear: (account) => {
      own.clear(account);
      ofOrganisations.clear(account);
    },
  };
}

/** The ids by organisation that `value` holds. */
const idsIn = (value: unknown): Readonly<Record<string, number | undefined>> | null =>
  typeof value === "object" && value !== null
    ? Object.fromEntries(
        Object.entries(value).filter(
          (entry): entry is [string, number] => typeof entry[1] === "number",
        ),
      )
    : null;

/** Asks the hub for the highest id above `newerThan`, or null when it holds none. */
export type AskNewest = (newerThan: number | null) => Promise<Outcome<number | null>>;

/**
 * Whether the hub holds a notification newer than the highest this device
 * showed: the mark on the profile tab and in the names of the links to the
 * list, or of the link to the list of an organisation. The snapshot is worked out from the two ids each time, so showing the list takes the mark away at once.
 */
export class NewNotifications {
  readonly #storage: SeenStorage;
  readonly #ask: AskNewest;
  readonly #listeners = new Set<() => void>();
  /** The highest id shown, here or, as the storage says, in another tab. */
  #seen: number | null;
  /** The highest id the hub named in the last answer; null before one, or when it named none. */
  #newest: number | null = null;
  /** Counts the looks at the list: an answer asked for before the last one is dropped. */
  #looks = 0;

  constructor(storage: SeenStorage, ask: AskNewest) {
    this.#storage = storage;
    this.#ask = ask;
    this.#seen = storage.read();
  }

  getSnapshot = (): boolean =>
    this.#newest !== null && (this.#seen === null || this.#newest > this.#seen);

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Asks the hub once. A failed answer leaves the mark as it was, as does one the list overtook. */
  async check(): Promise<void> {
    const looks = this.#looks;
    this.#seen = highest(this.#seen, this.#storage.read());
    const answer = await this.#ask(this.#seen);
    if (!answer.ok || looks !== this.#looks) return;
    this.#newest = answer.value;
    this.#changed();
  }

  /**
   * The list showed its first page: remembers its highest `id`, null for an
   * empty one, and takes the mark away, also if what lit it is gone.
   */
  shown(id: number | null): void {
    const seen = highest(highest(this.#seen, this.#storage.read()), id);
    if (seen !== null) this.#storage.write(seen);
    this.#seen = seen;
    this.#newest = null;
    this.#looks += 1;
    this.#changed();
  }

  #changed(): void {
    for (const listener of this.#listeners) listener();
  }
}

function highest(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return Math.max(a, b);
}
