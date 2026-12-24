// Whether this device is told of a new sign-in by push. The person's choice
// is this device's, the target is the hub's, and the subscription is the
// browser's or the phone's: `PushStore` brings the last two in line with the
// first. Whether the account is also told of news and of messages are choices
// at the hub, for all its devices.

import type { components } from "@whitespace/api-client";
import { MESSAGES_PATH } from "../messages/routes";
import type { AccountApi, Outcome } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { Problem } from "../session/problems";
import type { KeyValue } from "../stories/opened";

/** The two sentences of the notification, in the person's language, and where a press leads. */
export type PushWords = {
  readonly title: string;
  readonly body: string;
  readonly opens: "/signed-in-devices" | "/inbox" | typeof MESSAGES_PATH;
};

/** What an account chose about news: the hub's answer, with the hour in UTC. */
export type News = components["schemas"]["News"];

/** What an account chose for all its devices: news, and whether they tell of messages. */
export type PushChoices = Pick<components["schemas"]["PushSettings"], "news" | "messages">;

/**
 * The words for an account that is told of sign-ins alone, and for one that is
 * told of news or messages too. They follow from the choice, not from the
 * cause, which no push names.
 */
export type PushTexts = { readonly signIn: PushWords; readonly news: PushWords };

/** What the push worker, or the phone's module, tells the app. */
export type PushMessage = "pressed" | "subscription_changed";

type Target = components["schemas"]["NewPushTarget"];

/** The platform's side of a push: `webPush.ts` in the web build, `nativePush.ts` on a phone. */
export type PushPlatform = {
  /** The service that delivers it, as the hub names it. */
  readonly kind: Target["kind"];
  /** `home_screen`: only the app on the home screen can ask, as in a browser on an iPhone. */
  readonly permission: () => Promise<NotificationPermission | "unsupported" | "home_screen">;
  /** Asks the person, and resolves whether they allow it. Only in a press. */
  readonly ask: () => Promise<boolean>;
  /**
   * Makes sure that this device has a subscription, and resolves its
   * address. A browser's is for the hub's `key`, and its notification says
   * `words`; a phone has them in its own files (app.config.js).
   */
  readonly subscribe: (key: string, words: PushWords) => Promise<string>;
  /** Ends the subscription, if there is one, and closes what this device still shows. */
  readonly end: () => Promise<void>;
  /** Calls `onMessage` for each message of the worker. Returns a function that stops it. */
  readonly listen: (onMessage: (message: PushMessage) => void) => () => void;
};

/** A platform that takes no push, as some browsers. */
export const NO_PUSH: PushPlatform = {
  kind: "web",
  permission: async () => "unsupported",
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
   * `on`: the hub wakes this device, and the device shows it. `unsupported`:
   * the browser, the phone or this build takes no push. `home_screen`: the
   * browser takes one only for the app on the home screen. `no_key`: the hub
   * sends none of this kind. `denied`: the device's settings forbid it.
   * `refused`: the device or the hub did not take the subscription.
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
  /** What the hub last said that the account chose. Null before it said so. */
  readonly choices: PushChoices | null;
};

function targetOf(kind: Target["kind"], address: string): Target {
  switch (kind) {
    case "web":
      return { kind, endpoint: address };
    case "apple":
      return { kind, token: address };
    case "google":
      return { kind, installation_id: address };
  }
}

function wordsOf(choices: PushChoices | null, texts: PushTexts): PushWords {
  if (choices === null) return texts.signIn;
  if (choices.news.when !== "off") return texts.news;
  return choices.messages ? { ...texts.news, opens: MESSAGES_PATH } : texts.signIn;
}

export class PushStore {
  readonly #api: AccountApi;
  readonly #listeners = new Set<() => void>();
  /** The choice, for a storage that keeps nothing. */
  #choice: string | null = null;
  #snapshot: PushSnapshot = {
    state: { kind: "reading" },
    busy: false,
    offered: false,
    choices: null,
  };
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
  check(texts: PushTexts): Promise<void> {
    this.#last = this.#last.then(async () => {
      const state = await this.#converge(texts).catch(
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
  async press(what: "turn_on" | "turn_off" | "check", texts: PushTexts): Promise<void> {
    if (this.#snapshot.busy) return;
    this.#set({ busy: true });
    // Without a yes nothing is chosen, and the check says why.
    if (what === "turn_on" && (await this.#api.push.ask().catch(() => false))) this.#choose("on");
    if (what === "turn_off") this.#choose("off");
    await this.check(texts);
    this.#set({ busy: false });
  }

  /**
   * Where a press on the notification leads. It asks the hub if nobody knows
   * the choices yet. For an account that is told of both, `anythingNew` says
   * whether the list of notifications has something the person did not see.
   */
  async opens(texts: PushTexts, anythingNew: () => Promise<boolean>): Promise<PushWords["opens"]> {
    if (this.#snapshot.choices === null) await this.check(texts);
    const { choices } = this.#snapshot;
    const { opens } = wordsOf(choices, texts);
    if (opens !== texts.news.opens || choices?.messages !== true) return opens;
    return (await anythingNew()) ? opens : MESSAGES_PATH;
  }

  /** What the account chose, as the hub holds it now. */
  async readChoices(): Promise<Outcome<PushChoices>> {
    const answer = await this.#api.readPush();
    return answer.ok ? this.#holds(answer.value) : answer;
  }

  /** Chooses `news` for the account. This browser then shows the words that go with it. */
  async chooseNews(news: News, texts: PushTexts): Promise<Outcome<PushChoices>> {
    const answer = await this.#api.chooseNews(news);
    return answer.ok ? this.#took({ news: answer.value }, texts) : answer;
  }

  /** Chooses whether the account's devices tell of messages, as `chooseNews` does for news. */
  async chooseMessages(messages: boolean, texts: PushTexts): Promise<Outcome<PushChoices>> {
    const answer = await this.#api.chooseMessages(messages);
    return answer.ok ? this.#took({ messages: answer.value }, texts) : answer;
  }

  /** The hub holds `change`. What it holds besides is read, if nobody knows it. */
  async #took(change: Partial<PushChoices>, texts: PushTexts): Promise<Outcome<PushChoices>> {
    const { choices } = this.#snapshot;
    if (choices === null) return this.readChoices();
    const held = this.#holds({ ...choices, ...change });
    void this.check(texts);
    return held;
  }

  #holds({ news, messages }: PushChoices): Outcome<PushChoices> {
    const choices = { news, messages };
    this.#set({ choices });
    return { ok: true, value: choices };
  }

  async #converge(texts: PushTexts): Promise<PushState> {
    const { push } = this.#api;
    const permission = await push.permission();
    if (permission === "unsupported") return { kind: "unsupported" };
    const answer = await this.#api.readPush();
    if (!answer.ok) {
      // A blocked device: its last push has done its work.
      if (answer.problem.kind === "device_not_accepted") await push.end().catch(() => {});
      return { kind: "failed", problem: answer.problem };
    }
    this.#holds(answer.value);
    // Only a browser needs the hub's key. `null`: no push of this kind comes.
    const phone = answer.value.kinds.includes(push.kind) ? "" : null;
    const key = push.kind === "web" ? (answer.value.application_server_key ?? null) : phone;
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
    const endpoint = await push.subscribe(key, wordsOf(answer.value, texts)).catch(() => null);
    if (endpoint === null) return { kind: "refused" };
    if (!registered || choice !== endpoint) {
      const taken = await this.#api.registerPush(targetOf(push.kind, endpoint));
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
