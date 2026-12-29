// The way back by mail into this account, while one runs: somebody proved that
// they read the mailbox, and can have the account after 14 days if no device
// stops it (docs/decisions/0016-sign-in.md, section 4).

import type { components } from "@whitespace/api-client";
import type { AccountApi } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { Problem } from "../session/problems";
import type { KeyValue } from "../stories/opened";

/** One that runs, as the hub says it. All times are of its clock, in seconds. */
export type Takeover = components["schemas"]["RecoveryView"];

/** The days after the start on which the hub reminds the devices and the address. */
const REMINDERS = [7, 13, 14];

/**
 * The id that says a person answered "It was me" for this one. It counts until
 * the hub's next reminder: whoever holds the phone for a moment could else keep
 * the owner from hearing of it. The next one has another start.
 */
export const takeoverId = ({ started_at }: Takeover) => {
  const days = (Date.now() / 1000 - started_at) / 86_400;
  return `takeover:${started_at}:${REMINDERS.filter((day) => day <= days).length}`;
};

/** The last one that the hub told this device of. */
export function storedTakeover(storage: KeyValue | undefined): DeviceValue<Takeover> {
  return storedValue<Takeover>(storage, "whitespace.takeover", (value) => {
    if (typeof value !== "object" || value === null) return null;
    const found: Partial<Record<keyof Takeover, unknown>> = value;
    const { started_at, opens_at, ends_at } = found;
    return typeof started_at === "number" &&
      typeof opens_at === "number" &&
      typeof ends_at === "number"
      ? { started_at, opens_at, ends_at }
      : null;
  });
}

type Snapshot = {
  /** What the hub said last. Only its word that none runs ends it, also after a start without a network. */
  readonly running: Takeover | null;
  /** This device stopped one, and the person has not read yet what to do now. */
  readonly stopped: boolean;
};

/** Owns what the app knows of a way back into its account. */
export class TakeoverStore {
  #snapshot: Snapshot;
  /** One call at a time: a look from before a stop would bring the notice back. */
  #turn: Promise<unknown> = Promise.resolve();
  readonly #listeners = new Set<() => void>();
  readonly #api: Pick<AccountApi, "readTakeover" | "stopTakeover" | "takeoverStorage">;

  constructor(api: Pick<AccountApi, "readTakeover" | "stopTakeover" | "takeoverStorage">) {
    this.#api = api;
    this.#snapshot = { running: api.takeoverStorage().read(), stopped: false };
  }

  getSnapshot = (): Snapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Asks the hub whether one runs. Without an answer everything stays as it was. */
  look = (): Promise<void> =>
    this.#next(async () => {
      const answer = await this.#api.readTakeover().catch(() => null);
      if (answer?.ok) this.#know(answer.value, this.#snapshot.stopped && answer.value === null);
    });

  /** Stops it, or says why the hub did not. */
  stop = (): Promise<Problem | null> =>
    this.#next(async () => {
      const answer = await this.#api.stopTakeover();
      if (!answer.ok) return answer.problem;
      this.#know(null, true);
      return null;
    });

  /** The person read what to do after a stop. */
  dismiss = (): void => this.#set({ ...this.#snapshot, stopped: false });

  #know(running: Takeover | null, stopped: boolean): void {
    const storage = this.#api.takeoverStorage();
    if (running === null) storage.clear();
    else storage.write(running);
    this.#set({ running, stopped });
  }

  #set(snapshot: Snapshot): void {
    this.#snapshot = snapshot;
    for (const listener of this.#listeners) listener();
  }

  #next<T>(run: () => Promise<T>): Promise<T> {
    const result = this.#turn.then(run);
    this.#turn = result.catch(() => {});
    return result;
  }
}
