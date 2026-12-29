// The backup of this device's conversations (docs/protocol/messaging.md,
// section 11): when it is written, what it takes in, and how it ends. Only
// sealed bytes leave the device, and only the recovery phrase opens them.

import type { ApiError, components } from "@whitespace/api-client";
import { errorOf, Halt, need, problem } from "./answers.ts";
import { fromBase64, toBase64Url, toHex } from "./bytes.ts";
import {
  type HeldBackupKey,
  type Messenger,
  type RootKey,
  systemClock,
  type UnixSeconds,
  type ViewerState,
} from "./core.ts";
import { addCertificates, deviceKeys, keyHash, pinServedRootKey } from "./directory.ts";
import { CryptoError, call } from "./errors.ts";
import { uploadSealed } from "./messagePhotos.ts";
import {
  isInChain,
  type RestoreOptions,
  type RestoreResult,
  restoreBackups,
  type SavedChat,
} from "./messageRestore.ts";
import type { MessageLine, MessagesOptions } from "./messages.ts";
import type { Halt as UploadHalt, UploadRefusalCode } from "./publish.ts";

type Schemas = components["schemas"];

/** Where a part is and how to open it, as the index names it. */
export interface BackupPart {
  readonly content_id: string;
  readonly key: string;
  readonly size: number;
}

/** For each conversation the number of a line, by its id. */
type Numbers = Readonly<Record<string, number>>;

/** What this device knows of its backup. `MessageStore` keeps it sealed beside the lines. */
export interface BackupState {
  /** Whether the person asked for one. */
  readonly on: boolean;
  /** Whether the person said yes or no on this device. */
  readonly answered: boolean;
  /** The hub no longer had it: another device deleted it. The person has to ask for one again. */
  readonly gone: boolean;
  /** When the hub got the last one, by its clock. */
  readonly writtenAt: number | null;
  /** The statement of the key that it seals to, in base64url. */
  readonly statement: string | null;
  /** That of the key that the last one is sealed to. */
  readonly sealedTo: string | null;
  /** The parts that have no room for another line, and the last line in them. */
  readonly full: readonly BackupPart[];
  readonly done: Numbers;
  /** The last line in the last backup. */
  readonly saved: Numbers;
  /** Which conversation took the place of which, as the last backup says it. */
  readonly chains?: readonly string[];
  /** The backups of other devices whose messages are all on this one, and when the hub got them. */
  readonly taken: readonly { readonly device: string; readonly writtenAt: number }[];
}

export const NO_BACKUP: BackupState = {
  on: false,
  answered: false,
  gone: false,
  writtenAt: null,
  statement: null,
  sealedTo: null,
  full: [],
  done: {},
  saved: {},
  taken: [],
};

/** The state of a device whose person wants no backup. */
const off = ({ statement, taken }: BackupState): BackupState => ({
  ...NO_BACKUP,
  answered: true,
  statement,
  taken,
});

/** Which of `chats` took the place of which, to compare with the last backup. */
const chainsOf = (chats: readonly BackupChat[]) =>
  chats.flatMap(({ id, replaces }) => (replaces === undefined ? [] : [`${id} ${replaces}`]));

/** A conversation that a backup takes in. */
export interface BackupChat extends Pick<SavedChat, "id" | "with" | "replaces"> {
  readonly group: Omit<NonNullable<SavedChat["group"]>, "others"> | null;
  /** The last line in front of the first one that is still on its way. */
  readonly upto: number;
}

/** @internal What a backup needs of `Messages`. */
export interface Conversations {
  /** Runs `run` between the calls of the app, over what the store holds then. All others belong in there. */
  readonly step: <T>(run: () => Promise<T>) => Promise<T>;
  readonly state: () => BackupState;
  readonly save: (change: (state: BackupState) => BackupState) => Promise<void>;
  readonly chats: () => readonly BackupChat[];
  readonly others: (id: string) => readonly string[];
  readonly lines: (id: string, from: number, to: number) => Promise<MessageLine[]>;
  readonly messenger: () => Messenger;
  /** What `deviceKeys` reads, for the own account. */
  readonly standings: () => Promise<string>;
  /**
   * Puts the lines of backups among those of `chat`, each list in its order.
   * They get other numbers by it, so the next backup starts over.
   */
  readonly merge: (chat: SavedChat, saved: readonly MessageLine[][]) => Promise<void>;
  /** Changes whenever lines get other numbers. */
  readonly numbering: () => number;
}

/**
 * Why there is no backup of what came last.
 *
 * - `needs_key`: the account has no key to seal to, or a new phrase took
 *   the place of the one it had. `start` with the root key makes one.
 * - `gone`: another device deleted the backup of this one. None is written
 *   until `start` is called again.
 */
export type BackupHalt = "needs_key" | "gone" | ApiError | UploadHalt<UploadRefusalCode>;

export type BackupList =
  | {
      readonly ok: true;
      readonly backups: readonly (Schemas["BackupView"] & {
        readonly own: boolean;
        readonly behind: boolean;
      })[];
    }
  | { readonly ok: false; readonly error: ApiError };

export interface BackupOptions {
  readonly now?: boolean;
  readonly signal?: AbortSignal;
}

const HOUR = 3600;
const DAY = 24 * HOUR;
/** How many lines are read at once. */
const LINES = 200;
/** How long the JSON of the lines is that are sealed at once: mostly more than one part holds. */
const ENOUGH = 2 ** 21;
/** In front of a sealed part: how many lines are in it, and its key. */
const COUNT_BYTES = 4;
const KEY_BYTES = 32;

interface Waiting {
  readonly conversation: string;
  readonly place: number;
  readonly json: string;
}

/** Ends a run because of an upload. */
class UploadStop extends Error {
  readonly halt: UploadHalt<UploadRefusalCode>;

  constructor(halt: UploadHalt<UploadRefusalCode>) {
    super("a part did not get to the hub's storage");
    this.halt = halt;
  }
}

/** Ends a run because another tab wrote a part, the person turned the backup off, or a restore gave the lines other numbers. */
class Overtaken extends Error {}

/**
 * The backup of one device. Each device writes its own, and any device of the
 * account can list them. It lies in `Messages`, whose calls run beside a
 * backup that takes long.
 */
export class MessageBackup {
  readonly #options: MessagesOptions;
  readonly #from: Conversations;
  #running: Promise<BackupHalt | null> | null = null;
  #triedAt = 0;
  /** What the last try came to. */
  #halt: BackupHalt | null = null;

  /** @internal */
  constructor(options: MessagesOptions, from: Conversations) {
    this.#options = options;
    this.#from = from;
  }

  get state(): Pick<BackupState, "on" | "answered" | "gone" | "writtenAt"> {
    return this.#from.state();
  }

  /**
   * Turns the backup of this device on. `rootKey` is there while something of
   * the person opens it: then the devices of the account seal to its backup
   * key from now on. Without it the answer can be `needs_key`, and nothing
   * is on. The next `run` writes the backup.
   */
  start(rootKey: RootKey | null = null): Promise<BackupHalt | null> {
    return this.#answer(async () => {
      if ((await this.#key(rootKey)) === null) return "needs_key";
      await this.#from.save((state) => (state.on ? state : { ...off(state), on: true }));
      this.#triedAt = 0;
      this.#halt = null;
      return null;
    });
  }

  /** Notes that the person wants no backup, for a device that has none. */
  decline(): Promise<void> {
    return this.#from.step(() => this.#from.save((state) => (state.on ? state : off(state))));
  }

  /**
   * Deletes the backup of a device of the account, by default that of this
   * one, which then writes none any more. The hub refuses one of another
   * device to a device that signed in less than 14 days ago: `device_too_new`.
   */
  delete(device = this.#device): Promise<ApiError | null> {
    return this.#from
      .step(async () => {
        await this.#remove(device);
        // In this order: a stop in between looks like a backup that is gone.
        const own = device === this.#device;
        if (own) await this.#from.save(off);
        return null;
      })
      .catch(errorOf);
  }

  /**
   * The backups of the account, also those of devices that signed out. `own` is
   * that of this one. `behind`: the current phrase does not open it, and
   * `resealBackups` can change that.
   */
  list(): Promise<BackupList> {
    return this.#from
      .step(async () => {
        const own = this.#device;
        const key = await this.#key(null);
        const current = key && keyHash(this.#options.crypto, key.key);
        const backups = await this.#listed();
        const marked = backups.map((view) => ({
          ...view,
          own: view.device_key_id === own,
          behind: current !== null && view.recipient !== current,
        }));
        return { ok: true, backups: marked } as const;
      })
      .catch((error: unknown) => ({ ok: false, error: errorOf(error) }) as const);
  }

  /**
   * Brings back the messages that the other devices of the account backed up,
   * those that signed out too. `rootKey` opens them, also those that a change
   * of it left sealed to the key before. A conversation that this device is not in is `restored`. A message
   * that is here already does not come twice, so a call that ended early can
   * be made again.
   */
  restore(rootKey: RootKey, options: RestoreOptions): Promise<RestoreResult> {
    return restoreBackups(
      this.#options,
      this.#from,
      (signal) => this.#listed(signal),
      rootKey,
      options,
    );
  }

  /**
   * Writes a backup if it is on, something is new and the last one is an hour
   * old, or with `now` whatever its age, such as before a sign-out. With
   * nothing new it asks once a day whether the backup is still there and opens
   * with the phrase that counts, and writes it again if not. Call it after
   * `sync`. A message that is still on its way goes into a later one,
   * with those that follow it in its conversation. Between two tries it gives
   * what the last one came to.
   */
  run(options: BackupOptions = {}): Promise<BackupHalt | null> {
    // The one that runs may have found that it is too early.
    if (options.now && this.#running !== null) return this.#running.then(() => this.run(options));
    this.#running ??= this.#run(options)
      .catch((error: unknown) => {
        if (error instanceof Overtaken) return null;
        return error instanceof UploadStop ? error.halt : errorOf(error);
      })
      .then((halt) => {
        this.#halt = halt;
        return halt;
      })
      .finally(() => {
        this.#running = null;
      });
    return this.#running;
  }

  async #run({ now = false, signal }: BackupOptions): Promise<BackupHalt | null> {
    const clock = this.#clock();
    const due = await this.#from.step(
      async (): Promise<HeldBackupKey | "needs_key" | "gone" | "early" | null> => {
        const { on, writtenAt, saved, chains, sealedTo } = this.#from.state();
        if (!on) return null;
        const chats = this.#from.chats();
        const fresh =
          chats.some(({ id, upto }) => upto > (saved[id] ?? 0)) ||
          chainsOf(chats).join() !== (chains ?? []).join();
        const last = Math.max((fresh ? writtenAt : null) ?? 0, this.#triedAt);
        const early = Math.abs(clock - last) < (fresh ? HOUR : DAY);
        if ((!fresh && writtenAt === null) || (!now && early)) return "early";
        this.#triedAt = clock;
        const key = await this.#key(null);
        if (key === null) return "needs_key";
        await this.#listed();
        const { gone, statement } = this.#from.state();
        if (gone) return "gone";
        return fresh || statement !== sealedTo ? key : null;
      },
    );
    if (due === "early") return this.#halt;
    if (due === null || typeof due === "string") return due;
    const refused = (await this.#write(due, signal)) && (await this.#write(due, signal));
    if (refused) throw new Halt(refused);
    return null;
  }

  /** Writes one backup. Gives the hub's refusal if it lost a part: the next one brings all of them. */
  async #write({ key }: HeldBackupKey, signal: AbortSignal | undefined) {
    const { client, session } = this.#options;
    const { numbering, statement } = await this.#from.step(async () => ({
      numbering: this.#from.numbering(),
      statement: this.#from.state().statement,
    }));
    const { last, saved } = await this.#upload(signal, numbering);
    return this.#from.step(async () => {
      if (this.#from.numbering() !== numbering) throw new Overtaken();
      const { full, statement: sealedTo } = this.#from.state();
      // Another tab learned of a new phrase meanwhile: the next backup is for it.
      if (sealedTo !== statement) throw new Overtaken();
      const parts = [...full, ...(last === null ? [] : [last])];
      const all = this.#from.chats();
      const chats = all.filter((chat) => chat.id in saved || isInChain(all, chat));
      const index = {
        account: session.accountText,
        written_at: this.#clock(),
        conversations: chats.map(({ id, with: other, group, replaces }) => {
          if (group === null) return { id, with: other, group, replaces };
          const { name, founder, thread } = group;
          const others = this.#from.others(id);
          return { id, with: other, group: { name, others, founder, thread }, replaces };
        }),
        parts,
      };
      const payload = call(() => this.#from.messenger().writeIndex(JSON.stringify(index)));
      const sealed = toBase64Url(session.sealBackup(payload, key));
      const body = { index: sealed, parts: parts.map(({ content_id }) => content_id) };
      const answer = await client.put("/media/backups", { body });
      const refused = problem(answer);
      if (refused?.is("objects_missing")) {
        await this.#from.save((state) => ({ ...state, full: [], done: {} }));
        return refused;
      }
      const { written_at: writtenAt } = need(answer);
      await this.#from.save((state) =>
        state.on ? { ...state, writtenAt, saved, chains: chainsOf(all), sealedTo } : state,
      );
      // Another tab turned it off while this one wrote.
      if (this.#from.state().on) await this.#replace();
      else await this.#remove(this.#device);
      return null;
    });
  }

  /** Uploads what no full part holds. Gives the last part, which has room, and how far the parts go. */
  async #upload(
    signal: AbortSignal | undefined,
    numbering: number,
  ): Promise<{ last: BackupPart | null; saved: Numbers }> {
    const { crypto, client, fetch } = this.#options;
    const sends = { ...(fetch && { fetch }), ...(signal && { signal }) };
    const access = { ...sends, crypto, client, clock: () => this.#clock() };
    let { done, full } = this.#from.state();
    const saved: Record<string, number> = { ...done };
    const queue: Waiting[] = [];
    for (let enough = ENOUGH; ; ) {
      const made = await this.#from.step(async () => {
        const more = await this.#read(queue, saved, enough);
        if (queue.length === 0) return null;
        const lines = `[${queue.map(({ json }) => json).join()}]`;
        return { more, sealed: call(() => this.#from.messenger().sealLines(lines)) };
      });
      if (made === null) return { last: null, saved };
      const { more, sealed: bytes } = made;
      const taken = new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
      if (taken === queue.length && more) {
        enough *= 2;
        continue;
      }
      const sealed = bytes.slice(COUNT_BYTES + KEY_BYTES);
      const part = {
        content_id: crypto.contentIdText(sealed),
        key: toHex(bytes.subarray(COUNT_BYTES, COUNT_BYTES + KEY_BYTES)),
        size: sealed.length,
      };
      const there = await uploadSealed(access, null, part.content_id, sealed);
      if (typeof there !== "string") throw new UploadStop(there);
      if (taken === queue.length) return { last: part, saved };
      const ends = queue.splice(0, taken).map((line) => [line.conversation, line.place]);
      const before = full;
      done = { ...done, ...Object.fromEntries(ends) };
      full = [...full, part];
      await this.#from.step(async () => {
        await this.#from.save((state) =>
          state.on && state.full.length === before.length && this.#from.numbering() === numbering
            ? { ...state, full, done }
            : state,
        );
        if (this.#from.state().full.at(-1)?.content_id !== part.content_id) throw new Overtaken();
      });
    }
  }

  /** Reads lines into `queue` until it has `enough`, and moves `read` along. Says whether there are more. */
  async #read(queue: Waiting[], read: Record<string, number>, enough: number): Promise<boolean> {
    let size = queue.reduce((sum, { json }) => sum + json.length, 0);
    for (const { id: conversation, upto } of this.#from.chats()) {
      for (let from = (read[conversation] ?? 0) + 1; from <= upto; from += LINES) {
        if (size >= enough) return true;
        const to = Math.min(upto, from + LINES - 1);
        for (const [i, line] of (await this.#from.lines(conversation, from, to)).entries()) {
          if (line.kind !== "message" || line.text === null) continue;
          // It never reached a provider, so nobody can load it.
          if (line.photo?.locations.length === 0) continue;
          const place = from + i;
          const json = JSON.stringify({ ...line, conversation, place });
          queue.push({ conversation, place, json });
          size += json.length;
        }
        read[conversation] = to;
      }
    }
    return false;
  }

  /**
   * The key to seal to: that of the newest statement of the current root key,
   * which the hub or this device holds (protocol section 11.2). With `rootKey`
   * it is the one of its phrase, and a new statement says so if need be.
   */
  async #key(rootKey: RootKey | null): Promise<HeldBackupKey | null> {
    const { client, viewer, session } = this.#options;
    const { account } = session;
    addCertificates(viewer, need(await client.get("/directory/hub-keys")).certificates);
    const read = { path: { account: session.accountText }, cache: "reload" } as const;
    const root = need(await client.get("/directory/accounts/{account}/root-key", read));
    pinServedRootKey(viewer, account, root);
    const served = need(await client.get("/identity/backup-key")).statement ?? null;
    const { statement: held } = this.#from.state();
    let statement = served;
    let key = keyOf(viewer, account, served, held);
    if (key === null) {
      statement = held;
      key = keyOf(viewer, account, held, null);
    }
    const right = rootKey?.backupKey;
    if (rootKey != null && (key === null || toHex(key.key) !== toHex(right ?? key.key))) {
      const signed = rootKey.signBackupKey(account, (key?.number ?? 0) + 1, this.#clock());
      statement = signed.body.statement;
      // Fails for a phrase that is not the account's any more.
      key = viewer.backupKey(account, signed.envelope, null);
    }
    if (key === null) statement = null;
    if (statement !== null && statement !== served) {
      need(await client.put("/identity/backup-key", { body: { statement } }));
    }
    if (statement !== held) await this.#from.save((state) => ({ ...state, statement }));
    return key;
  }

  /** The backups of the account. Notes if that of this device is not among them any more. */
  async #listed(signal?: AbortSignal): Promise<readonly Schemas["BackupView"][]> {
    const { client } = this.#options;
    const { backups } = need(await client.get("/media/backups", { ...(signal && { signal }) }));
    const there = backups.some(({ device_key_id }) => device_key_id === this.#device);
    if (!there && this.#from.state().writtenAt !== null) {
      await this.#from.save((state) => ({ ...off(state), gone: true }));
    }
    return backups;
  }

  /**
   * Deletes the backups whose messages are in that of this device now, once
   * nobody can write them any more: the devices that wrote them are signed
   * out. The hub lets a new device do so after 14 days.
   */
  async #replace(): Promise<void> {
    const { taken } = this.#from.state();
    if (taken.length === 0) return;
    const backups = await this.#listed();
    const keys = deviceKeys(this.#options.crypto, await this.#from.standings());
    const left: BackupState["taken"][number][] = [];
    for (const one of taken) {
      const now = backups.find((view) => view.device_key_id === one.device);
      // One that was written since holds more than came from it.
      if (now?.written_at !== one.writtenAt) continue;
      const path = { device_key_id: one.device };
      const gone =
        keys.get(one.device)?.active === false &&
        need(
          await this.#options.client.delete("/media/backups/{device_key_id}", { path }),
          "device_too_new",
        ) !== null;
      if (!gone) left.push(one);
    }
    if (left.length < taken.length) await this.#from.save((state) => ({ ...state, taken: left }));
  }

  async #remove(device: string): Promise<void> {
    const path = { device_key_id: device };
    need(await this.#options.client.delete("/media/backups/{device_key_id}", { path }));
  }

  /** Runs a call of the app that can end for want of a key. */
  #answer(run: () => Promise<BackupHalt | null>): Promise<BackupHalt | null> {
    return this.#from.step(run).catch(errorOf);
  }

  #clock(): UnixSeconds {
    return (this.#options.clock ?? systemClock)();
  }

  get #device(): string {
    return toHex(this.#options.session.deviceKeyId);
  }
}

/** The key that `statement` names, or `null` if there is none that counts. */
function keyOf(
  viewer: ViewerState,
  account: Uint8Array,
  statement: string | null,
  held: string | null,
): HeldBackupKey | null {
  if (statement === null) return null;
  try {
    return viewer.backupKey(
      account,
      fromBase64(statement),
      held === null ? null : fromBase64(held),
    );
  } catch (error) {
    // Of a replaced root key, or older than the held one.
    const passed = ["wrong_signer", "broken_chain"];
    if (error instanceof CryptoError && passed.includes(error.code)) return null;
    throw error;
  }
}
