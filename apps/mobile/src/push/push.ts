// Whether this browser is told of a new sign-in by push. The person's
// choice is this device's, the target is the hub's, and the subscription is
// the browser's: `PushStore` brings the last two in line with the first.

import type { AccountApi } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { Problem } from "../session/problems";
import type { KeyValue } from "../stories/opened";

/** The two sentences of the notification, in the person's language. */
export type PushWords = { readonly title: string; readonly body: string };

/** What the push worker tells the app's pages. */
export type PushMessage = "open_devices" | "subscription_changed";

/** The platform's side of a push: `webPush.ts` in the web build. */
export type PushPlatform = {
  /** `home_screen`: only the app on the home screen can ask, as on an iPhone. */
  readonly permission: () => NotificationPermission | "unsupported" | "home_screen";
  /** Asks the person, and resolves whether they allow it. Only in a press. */
  readonly ask: () => Promise<boolean>;
  /**
   * Makes sure that this browser has a subscription for the hub's `key`
   * whose notification says `words`, and resolves its address.
   */
  readonly subscribe: (key: string, words: PushWords) => Promise<string>;
  /** Ends the subscription, if there is one, and closes what this browser still shows. */
  readonly end: () => Promise<void>;
  /** Calls `onMessage` for each message of the worker. Returns a function that stops it. */
  readonly listen: (onMessage: (message: PushMessage) => void) => () => void;
};

/** A platform that takes no push: some browsers, and the phones for now. */
export const NO_PUSH: PushPlatform = {
  permission: () => "unsupported",
  ask: async () => false,
  subscribe: () => Promise.reject(new Error("no push on this platform")),
  end: async () => {},
  listen: () => () => {},
};

/**
 * What the person chose on this device: `off`, `on`, or, once the hub took
 * it, the address of the subscription. Nothing is stored before they choose.
 */
export function storedPushChoice(storage: KeyValue | undefined): DeviceValue<string> {
  return storedValue(storage, "whitespace.push", (value) =>
    typeof value === "string" ? value : null,
  );
}

export type PushState =
  /**
   * `on`: the hub wakes this browser, and the browser shows it. `unsupported`:
   * the browser takes no push. `home_screen`: it takes one only for the app
   * on the home screen. `no_key`: the hub sends none. `denied`: the browser's
   * settings forbid it. `refused`: the browser or the hub did not take the
   * subscription.
   */
  | {
      readonly kind:
        | "reading"
        | "on"
        | "off"
        | "unsupported"
        | "home_screen"
        | "no_key"
        | "denied"
        | "refused";
    }
  /** A request failed, so nobody knows. */
  | { readonly kind: "failed"; readonly problem: Problem };

export type PushSnapshot = {
  readonly state: PushState;
  /** A press runs. */
  readonly busy: boolean;
  /** The app offers to turn it on, until the person answers. */
  readonly offered: boolean;
};

export class PushStore {
  readonly #api: AccountApi;
  readonly #listeners = new Set<() => void>();
  /** The choice, for a storage that keeps nothing. */
  #choice: string | null = null;
  #snapshot: PushSnapshot = { state: { kind: "reading" }, busy: false, offered: false };
  /** The last check, so that two never run at once. */
  #last: Promise<void> = Promise.resolve();

  constructor(api: AccountApi) {
    this.#api = api;
  }

  getSnapshot = (): PushSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Brings the hub and the browser in line with the choice, and reads where they stand. */
  check(words: PushWords): Promise<void> {
    this.#last = this.#last.then(async () => {
      const state = await this.#converge(words).catch(
        (): PushState => ({ kind: "failed", problem: { kind: "unexpected" } }),
      );
      // The offer also shows why turning it on did not work.
      const possible = state.kind === "off" || state.kind === "home_screen";
      const open = possible || (state.kind !== "on" && this.#snapshot.offered);
      this.#set({ state, offered: open && this.#chosen() !== "off" });
    });
    return this.#last;
  }

  /** What a press does. Browsers let a page ask for the permission only in the press itself. */
  async press(what: "turn_on" | "turn_off" | "check", words: PushWords): Promise<void> {
    if (this.#snapshot.busy) return;
    this.#set({ busy: true });
    // Without a yes nothing is chosen, and the check says why.
    if (what === "turn_on" && (await this.#api.push.ask().catch(() => false))) this.#choose("on");
    if (what === "turn_off") this.#choose("off");
    await this.check(words);
    this.#set({ busy: false });
  }

  async #converge(words: PushWords): Promise<PushState> {
    const { push } = this.#api;
    const permission = push.permission();
    if (permission === "unsupported") return { kind: "unsupported" };
    const answer = await this.#api.readPush();
    if (!answer.ok) {
      // A blocked device: its last push has done its work.
      if (answer.problem.kind === "device_not_accepted") await push.end().catch(() => {});
      return { kind: "failed", problem: answer.problem };
    }
    const key = answer.value.application_server_key ?? null;
    const registered = (answer.value.registered ?? null) !== null;
    const choice = this.#chosen();
    // A device with a target and no choice lost its storage, not its wish.
    const wanted = choice === null ? registered : choice !== "off";
    if (!wanted || key === null || permission !== "granted") {
      // Also ends what an account that left this browser may have left behind.
      // The hub's target goes also when the browser fails here.
      await push.end().catch(() => {});
      const removed = registered ? await this.#api.removePush() : null;
      if (removed?.ok === false) return { kind: "failed", problem: removed.problem };
      if (key === null) return { kind: "no_key" };
      const barred = permission === "denied" || permission === "home_screen";
      return { kind: barred ? permission : "off" };
    }
    const endpoint = await push.subscribe(key, words).catch(() => null);
    if (endpoint === null) return { kind: "refused" };
    if (!registered || choice !== endpoint) {
      const taken = await this.#api.registerPush(endpoint);
      if (!taken.ok) return { kind: "failed", problem: taken.problem };
      if (!taken.value) return { kind: "refused" };
      // Unless another tab turned it off meanwhile: the next check ends it.
      if (this.#chosen() !== "off") this.#choose(endpoint);
    }
    return { kind: "on" };
  }

  #chosen(): string | null {
    return this.#api.pushChoice().read() ?? this.#choice;
  }

  #choose(choice: string): void {
    this.#choice = choice;
    this.#api.pushChoice().write(choice);
  }

  #set(change: Partial<PushSnapshot>): void {
    this.#snapshot = { ...this.#snapshot, ...change };
    for (const listener of this.#listeners) listener();
  }
}
