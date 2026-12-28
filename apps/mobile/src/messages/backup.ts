// The backup of the conversations of this device, for the pages that show it.
// `MessageBackup` of the client core owns whether there is one and when it was
// written; this turns it on with the root key, and off, says why the last one
// is missing, and brings back what other devices backed up.

import type { BackupHalt, Restored } from "@whitespace/crypto";
import { placeOf } from "../compose/refusals";
import type { BothWords, Resealed } from "../devices/replacement";
import { HeldWords } from "../onboarding/heldWords";
import type { AccountApi } from "../session/controller";
import { type Problem, problemOf, problemOfThrown } from "../session/problems";
import type { DraftClock } from "../state/draft";
import { MESSAGES_OFFERED } from "./offered";

/** How long a sign-out waits for a backup. What a try uploaded stays, so the next one goes on from there. */
const SIGN_OUT_MS = 60_000;

type Messages = Awaited<ReturnType<AccountApi["openMessages"]>>;

export type BackupSnapshot = {
  /** `null` until the messages are open. */
  readonly state: Messages["backup"]["state"] | null;
  /** Why what came last is in no backup. `needs_phrase`: it takes the recovery phrase to go on. */
  readonly halt: Problem | "needs_phrase" | null;
  /**
   * Whether the hub has backups of other devices of the account. `too_new`: it
   * does, and does not let this device delete them yet. `null`: not known.
   */
  readonly others: "none" | "some" | "too_new" | null;
  /** Whether one of those opens only with a recovery phrase from before. */
  readonly behind: boolean;
  /** The last restore, until the person read it. */
  readonly restore: Restore | null;
};

/** What came back from the backups of other devices. */
export type Restore = {
  readonly running: boolean;
  /** When the newest of them was written: nothing that came later is in it. */
  readonly upto: number | null;
  /**
   * Why some did not come, which another try can bring. `parts`: the hub's
   * storage did not give all, or the recovery phrase was gone too early.
   */
  readonly missing: Problem | "parts" | null;
  /** Whether one opens only with a recovery phrase from before. */
  readonly earlier: boolean;
  /** Whether no device of the account wrote one of them as it is. */
  readonly unverified: boolean;
  /** Whether nobody looked for them: this device signed in, and what the others hold did not come along. */
  readonly leftBehind?: true;
};

const RUNNING: Restore = {
  running: true,
  upto: null,
  missing: null,
  earlier: false,
  unverified: false,
};

type Api = Pick<
  AccountApi,
  "holdsMessages" | "newestBackup" | "replacement" | "restoreMessages" | "withRootKey"
>;

function haltOf(halt: BackupHalt | null): BackupSnapshot["halt"] {
  // `state` says that it is gone.
  if (halt === null || halt === "gone") return null;
  if (halt === "needs_phrase") return halt;
  switch (halt.kind) {
    case "retry":
      return { kind: halt.reason === "network" ? "unreachable" : "server" };
    case "aborted":
      return { kind: "unreachable" };
    case "refused": {
      const place = placeOf(halt.refusal.code, null, [], []);
      return place.at === "screen" ? place.problem : { kind: "refused" };
    }
    default:
      return problemOf(halt, "signed");
  }
}

export class BackupStore {
  readonly #api: Api;
  readonly #open: () => Promise<Messages>;
  readonly #after: DraftClock["after"];
  readonly #restored: () => void;
  #snapshot: BackupSnapshot = {
    ...{ state: null, halt: null, others: null },
    ...{ behind: false, restore: null },
  };
  /** The recovery phrase of a restore, for one more try. */
  readonly #words = new HeldWords<string>();
  readonly #stop = new AbortController();
  readonly #listeners = new Set<() => void>();

  /** `open` gives the messages, and loads them if need be. `restored` hears that others came. */
  constructor(
    api: Api,
    open: () => Promise<Messages>,
    after: DraftClock["after"],
    restored: () => void,
  ) {
    this.#api = api;
    this.#open = open;
    this.#after = after;
    this.#restored = restored;
  }

  getSnapshot = (): BackupSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Writes a backup if one is on and due, or with `now` if one is on. Belongs after each look for messages. */
  async run(messages: Messages, now = false): Promise<void> {
    this.#tell(messages, this.#snapshot.halt);
    try {
      this.#tell(messages, haltOf(await messages.backup.run({ now })));
    } catch {
      // The store of the device is gone, as after a sign-out.
    }
  }

  /**
   * Turns the backup on and starts to write it. `phrase` is what the person
   * typed, or `null` while nobody asked them. `needs_phrase`: it does not go
   * without.
   */
  async start(phrase: string | null): Promise<Problem | "needs_phrase" | null> {
    const messages = await this.#open();
    const started = await this.#api.withRootKey(phrase, (key) => messages.backup.start(key));
    if (!started.ok) return started.problem;
    if (started.value !== null) return haltOf(started.value);
    void this.run(messages, true);
    return null;
  }

  /** The person wants none. */
  async decline(): Promise<Problem | null> {
    const messages = await this.#open();
    await messages.backup.decline();
    this.#tell(messages, null);
    return null;
  }

  /**
   * Brings back what other devices of the account backed up. `phrase` is what
   * the person typed. The problem says what is wrong with it; what else
   * became of the restore is in the snapshot. The phrase stays for one more
   * try, unless nothing is missing or the person leaves the app.
   */
  async restore(phrase: string): Promise<Problem | null> {
    const right = await this.#api.withRootKey(phrase, async () => null);
    if (!right.ok) return right.problem;
    this.#words.hold(phrase);
    await this.#restore(true);
    return null;
  }

  /** Tries once more with the phrase that `restore` got. `false`: it is gone. */
  again(): boolean {
    if (this.#words.get() === null) return false;
    void this.#restore(false);
    return true;
  }

  /** `more`: the phrase stays for another try if something is missing. */
  async #restore(more: boolean): Promise<void> {
    if (this.#snapshot.restore?.running) return;
    this.#set({ restore: RUNNING });
    let restore: Restore | null;
    try {
      restore = await this.#bringBack();
    } catch (error: unknown) {
      restore = { ...RUNNING, running: false, missing: problemOfThrown(error) };
    }
    if (!more || restore === null || restore.missing === null) this.#words.drop();
    this.#set({ restore });
    if (restore !== null) this.#restored();
  }

  /** `null`: there is no backup of another device. */
  async #bringBack(): Promise<Restore | null> {
    // Asked first, so an account without a backup loads no messenger.
    const newest = await this.#api.newestBackup();
    const ended = { ...RUNNING, running: false };
    if (!newest.ok) return { ...ended, missing: newest.problem };
    if (newest.value === null) return null;
    this.#set({ restore: { ...RUNNING, upto: newest.value } });
    const messages = await this.#open();
    const phrase = this.#words.get();
    if (phrase === null) return { ...ended, missing: "parts" };
    const answer = await this.#api.restoreMessages(messages, phrase, this.#stop.signal);
    if (!answer.ok) return { ...ended, missing: answer.problem };
    const has = (result: Restored["result"]) => answer.value.some((one) => one.result === result);
    const came = answer.value.filter(({ result }) => result === "whole" || result === "partly");
    return {
      running: false,
      upto: came.length === 0 ? null : Math.max(...came.map((one) => one.writtenAt)),
      missing: has("partly") ? "parts" : null,
      earlier: has("other_phrase"),
      unverified: has("unverified"),
    };
  }

  /** Says that this device signed in without the messages of the others. */
  leftBehind(): void {
    this.#set({ restore: { ...RUNNING, running: false, leftBehind: true } });
  }

  /** The person read what came back. */
  dismiss = (): void => {
    this.#words.drop();
    this.#set({ restore: null });
  };

  /** Changes the backups that the phrase from before opens to the one that counts, and says what is wrong. */
  async reseal(words: BothWords): Promise<Extract<Resealed, { readonly problem: Problem }> | null> {
    const answer = await this.#api.replacement.reseal(words);
    if ("problem" in answer) return answer;
    await this.look();
    return null;
  }

  /** Stops a restore and lets go of the phrase, once the session is over. */
  close(): void {
    this.#stop.abort();
    this.#words.drop();
  }

  /** Reads whether other devices of the account have backups. */
  async look(): Promise<void> {
    const listed = await (await this.#open()).backup.list();
    if (!listed.ok) return;
    const others = listed.backups.filter(({ own }) => !own);
    this.#set({
      others: others.length > 0 ? "some" : "none",
      behind: others.some(({ behind }) => behind),
    });
  }

  /** Turns the backup of this device off and deletes it, then those of the other devices. */
  async turnOff(): Promise<Problem | null> {
    const messages = await this.#open();
    const error = await messages.backup.delete();
    this.#tell(messages, error === null ? null : this.#snapshot.halt);
    return error === null ? this.deleteOthers() : problemOf(error, "signed");
  }

  /** Deletes the backups of the other devices, or notes that the hub does not let this one do it yet. */
  async deleteOthers(): Promise<Problem | null> {
    const { backup } = await this.#open();
    const listed = await backup.list();
    if (!listed.ok) return problemOf(listed.error, "signed");
    for (const { own, device_key_id: device } of listed.backups) {
      const error = own ? null : await backup.delete(device);
      if (error === null) continue;
      const tooNew = error.kind === "problem" && error.is("device_too_new");
      this.#set({ others: tooNew ? "too_new" : "some" });
      return tooNew ? null : problemOf(error, "signed");
    }
    this.#set({ others: "none", behind: false });
    return null;
  }

  /**
   * Before a sign-out, which deletes the messages of this device: fetches what
   * waits at the hub and writes a backup, if one is on. The problem says that
   * there is none of what came last.
   */
  async beforeSignOut(): Promise<Problem | null> {
    if (!MESSAGES_OFFERED) return null;
    let last: number | null = null;
    const stop = new AbortController();
    const drop = this.#after(SIGN_OUT_MS, () => stop.abort());
    try {
      // Loads no messenger on a device that never had messages.
      if (!(await this.#api.holdsMessages())) return null;
      const messages = await this.#open();
      if (!messages.backup.state.on) return null;
      last = messages.backup.state.writtenAt;
      // What does not come is not here, so it is in no backup either.
      const missed = await messages.sync();
      const halt = await messages.backup.run({ now: true, signal: stop.signal });
      this.#tell(messages, haltOf(halt));
      if (missed === null && halt === null) return null;
    } catch {
      // As without an answer: the messages did not load, or the store is gone.
    } finally {
      drop();
    }
    return { kind: "backup", last };
  }

  #tell({ backup: { state } }: Messages, halt: BackupSnapshot["halt"]): void {
    this.#set({ state, halt });
  }

  #set(change: Partial<BackupSnapshot>): void {
    const next = { ...this.#snapshot, ...change };
    const keys = ["state", "halt", "others", "behind", "restore"] as const;
    if (keys.every((key) => next[key] === this.#snapshot[key])) return;
    this.#snapshot = next;
    for (const listener of this.#listeners) listener();
  }
}
