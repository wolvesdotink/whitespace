// The backup of the conversations of this device, for the pages that show it.
// `MessageBackup` of the client core owns whether there is one and when it was
// written; this turns it on with the root key, and off, and says why the last
// one is missing.

import type { BackupHalt } from "@whitespace/crypto";
import { placeOf } from "../compose/refusals";
import type { AccountApi } from "../session/controller";
import { type Problem, problemOf } from "../session/problems";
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
};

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
  readonly #api: Pick<AccountApi, "holdsMessages" | "withRootKey">;
  readonly #open: () => Promise<Messages>;
  readonly #after: DraftClock["after"];
  #snapshot: BackupSnapshot = { state: null, halt: null, others: null };
  readonly #listeners = new Set<() => void>();

  /** `open` gives the messages, and loads them if need be. */
  constructor(
    api: Pick<AccountApi, "holdsMessages" | "withRootKey">,
    open: () => Promise<Messages>,
    after: DraftClock["after"],
  ) {
    this.#api = api;
    this.#open = open;
    this.#after = after;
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

  /** Reads whether other devices of the account have backups. */
  async look(): Promise<void> {
    const listed = await (await this.#open()).backup.list();
    if (!listed.ok) return;
    this.#set({ others: listed.backups.some(({ own }) => !own) ? "some" : "none" });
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
    this.#set({ others: "none" });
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
    const keys = ["state", "halt", "others"] as const;
    if (keys.every((key) => next[key] === this.#snapshot[key])) return;
    this.#snapshot = next;
    for (const listener of this.#listeners) listener();
  }
}
