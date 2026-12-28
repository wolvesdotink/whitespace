// The conversations of this device: what the app calls to list them, to
// start one, and to send and read messages. crates/ws-mls does the protocol
// (docs/protocol/messaging.md); this asks the hub and writes the rows.

import {
  type ApiClient,
  type ApiError,
  ApiProblem,
  type components,
  knownCode,
  messagingProblemCodes,
} from "@whitespace/api-client";
import { errorOf, Halt, need, problem } from "./answers.ts";
import { toHex } from "./bytes.ts";
import {
  type Clock,
  type Messenger,
  type OpenMessenger,
  type Session,
  systemClock,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { accountStandings } from "./directory.ts";
import type { DownloadOptions } from "./download.ts";
import { CryptoError, call } from "./errors.ts";
import { loadMessenger } from "./loadMessenger.ts";
import { type BackupChat, type BackupState, MessageBackup, NO_BACKUP } from "./messageBackup.ts";
import {
  downloadSealed,
  isFinal,
  type MessagePhoto,
  type PhotoHalt,
  type PhotoResult,
  uploadSealed,
} from "./messagePhotos.ts";
import { mergeLines, type SavedChat } from "./messageRestore.ts";
import { HEAD, MESSAGE, type MessageStore, sameHead } from "./messageStore.ts";

type Schemas = components["schemas"];

/** Names a message in a conversation, with the account that sent it. */
export interface MessageRef {
  /** 32 hex digits. */
  readonly id: string;
  readonly account: string;
}

/** Names a story by its content id, 66 hex digits. Nothing proves whose it is, or that there is one. */
export interface StoryRef {
  readonly story: string;
}

/** A device in a conversation, by its device key. */
export interface MessageDevice {
  readonly account: string;
  readonly device: string;
}

type Package = MessageDevice & { readonly data: string };

/**
 * What a report of a message needs beside its line (messaging protocol,
 * section 12.2). `plaintext` is `null` if the client core can make it again
 * from the line.
 */
export type Evidence = Readonly<Record<"device" | "tag" | "opening_key", string>> & {
  readonly epoch: number;
  readonly plaintext: string | null;
};

/** A line of a conversation. */
export type MessageLine =
  | {
      readonly kind: "message";
      /** The id its sender gave it, or `null` if this version cannot read it. */
      readonly id: string | null;
      readonly account: string;
      /** When the hub received it, or for one of this device when it was written. */
      readonly at: number;
      /** `null` for a message that this version cannot show. With a photo its caption, or empty. */
      readonly text: string | null;
      readonly photo?: MessagePhoto;
      /** What it answers. */
      readonly replyTo: MessageRef | StoryRef | null;
      /** Without it nobody can report the message, such as one that came before devices kept it. */
      readonly evidence?: Evidence | null;
      /**
       * `waiting` until the hub took it, for one that this device sends. `sent`
       * does not say that a device of the other account got it: the hub drops
       * it for one that is `behind` and tells nobody. The hub did not confirm a
       * `refused` one, such as for a block, nor a `late` one before the
       * conversation ended. The other account can have either, if the hub took
       * it and its answer was lost.
       */
      readonly state: "received" | "waiting" | "sent" | "refused" | "late";
    }
  /** The devices of the conversation changed, and with them perhaps who is in it. */
  | {
      readonly kind: "devices";
      readonly at: number;
      readonly added: readonly MessageDevice[];
      readonly removed: readonly MessageDevice[];
      /** The accounts that came in, and those that left or were taken out. */
      readonly came: readonly string[];
      readonly went: readonly string[];
    }
  /** The founder gave the group a name. */
  | { readonly kind: "name"; readonly at: number; readonly name: string }
  /**
   * An account that this one blocks wrote in the group or named it, once or
   * more in a row. What it wrote is not kept, also for the time after an unblock.
   */
  | { readonly kind: "hidden"; readonly at: number; readonly account: string };

type MessageOf = Extract<MessageLine, { kind: "message" }>;

/**
 * - `new`: the hub has not confirmed it. Messages wait.
 * - `refused`: the hub did not take it, such as for a block.
 * - `left`: this account ended it. `gone`: the other account did, or was
 *   deleted, or nobody else is left in the group.
 * - `behind`, `stuck`: this device cannot go on, for `behind` because the hub
 *   dropped entries that it did not fetch for 30 days or had no room for, for
 *   `stuck` because of a broken commit or welcome. It asks to be added again
 *   (protocol section 7.7), and is `open` once a device that can go on did
 *   that. If there is none, it stays so, and the app can start a new one.
 * - `ended`: over for this device.
 * - `restored`: its lines come from a backup, and this device is not in it.
 *   Nothing can be sent and nothing comes until a device that is in it, of any
 *   account, adds this one. Then it is `open`.
 */
export type ConversationState =
  | "new"
  | "open"
  | "refused"
  | "left"
  | "gone"
  | "behind"
  | "ended"
  | "stuck"
  | "restored";

/** What a group has that a direct chat has not. `Messages.members` says who is in it. */
export interface Group {
  /**
   * The account that started it, which alone brings people in, takes them out
   * and gives it a name, or `null` if that was deleted before this device came
   * in. The hub says who it is, and nothing here tells a later deletion.
   */
  readonly founder: string | null;
  readonly name: string | null;
  /**
   * The request to work together whose thread it carries (protocol section
   * 7.9). It has no founder: the hub says who belongs to it, and the device of
   * any member brings in who is missing.
   */
  readonly thread?: string | undefined;
  /** A device of a member did not come in, because the group holds as many as it can. */
  readonly full: boolean;
}

/** A direct chat with one other account, or a group. */
export type Conversation = Common &
  (
    | {
        /** The other account, 32 hex digits. */
        readonly with: string;
        readonly group: null;
      }
    | { readonly with: null; readonly group: Group }
  );

interface Common {
  /** 64 hex digits. */
  readonly id: string;
  readonly state: ConversationState;
  /** How many lines it has: they are numbered from 1. */
  readonly lines: number;
  /** When its last message came or was written, or `null` for one without a message. */
  readonly at: number | null;
  /** Whether another account wrote since `seen`. */
  readonly unread: boolean;
}

/** A conversation as the row `index` holds it. */
type Entry = Conversation & {
  /** The numbers of the lines that the hub has not taken yet. */
  readonly waiting: readonly number[];
  /** The members have to be sent the name of the group, which this account founded. */
  readonly nameDue?: boolean;
  /** The account whose `hidden` line is the last one. */
  readonly hidden?: string;
  /** Whether this account leaves because it met one that it blocks. It keeps nothing of the group. */
  readonly met?: boolean;
  readonly tried?: Tried;
  /** The other accounts in a group, as the backup that it came from says. */
  readonly others?: readonly string[];
};

/**
 * For each account the devices for which the hub was last asked for key
 * packages, and when to ask `again`. `wait` is how long that is after an
 * answer without any package, and 0 after one with some.
 */
type Tried = Readonly<
  Record<
    string,
    { readonly devices: readonly string[]; readonly again: number; readonly wait: number }
  >
>;

/** The key packages that the hub handed out, and whom not to ask for again yet. */
interface Packages {
  readonly got: readonly Package[];
  readonly tried: Tried;
}

interface Index {
  /** Each keeps its place, which names its lines. */
  readonly conversations: readonly Entry[];
  /** When the hub last took regular key packages, took one of last resort, and refused some. */
  readonly packages: number;
  readonly lastResort: number;
  readonly refused: number;
  /** How often a restore gave lines other numbers. */
  readonly numbering?: number;
  /**
   * The groups in which this device cannot go on, also one that it never got
   * into, and from when on it asks the hub (again) to be added.
   */
  readonly lost?: Readonly<Record<string, number>>;
}

/** What to write beside the changes of the messenger. */
interface Rows {
  readonly index?: Index;
  readonly lines?: readonly (readonly [name: string, line: MessageLine])[];
  readonly backup?: BackupState;
  /** A sealed photo that waits, or `null` once it does no more. */
  readonly sealed?: readonly [name: string, bytes: Uint8Array | null];
}

/** What `Messenger.process` says of an entry of the queue. */
type Outcome =
  | {
      kind: "message";
      id: string | null;
      text: string | null;
      photo?: MessagePhoto;
      reply_to: MessageRef | StoryRef | null;
      evidence: Evidence | null;
    }
  | { kind: "name"; name: string }
  | { kind: "joined"; with: string | null }
  | {
      kind: "changed";
      added: MessageDevice[];
      removed: MessageDevice[];
      came: string[];
      went: string[];
    }
  | { kind: "devices_go" | "ended" | "left_out" | "repeated" | "refused" | "stuck" };

type Request =
  | { create: Schemas["CreateGroupInput"] }
  | { commit: Schemas["CommitInput"] }
  | { leave: Schemas["LeaveInput"] }
  | null;

export interface MessagesOptions {
  readonly crypto: WhitespaceCrypto;
  /** Signs with `session`. */
  readonly client: ApiClient;
  /** Uploads the photos. Defaults to `globalThis.fetch`. */
  readonly fetch?: (input: string, init: RequestInit) => Promise<Response>;
  readonly session: Session;
  /** Verifies the directory's answers. The caller stores it afterwards. */
  readonly viewer: ViewerState;
  readonly store: MessageStore;
  readonly clock?: Clock;
}

/** `not_reachable` gives no reason, as the hub gives none. */
export type StartResult =
  | { readonly ok: true; readonly id: string }
  | { readonly ok: false; readonly error: ApiError | "not_reachable" };

/**
 * Why a group was not started or changed.
 *
 * - `not_reachable`: the hub does not bring these accounts together, and gives
 *   no reason.
 * - `account_left`: somebody left the group, and nobody brings them back.
 * - `group_full`: a group holds 100 devices. `too_many_added`: these accounts
 *   have more devices than come in at once, which is 32.
 * - `no_device`: the account lost its last device, and can be taken out once it
 *   is back with another.
 * - `thread_exists`: a thread has its group, and a device in it has to bring
 *   this one in. `thread_closed`: nobody writes in it at the moment.
 * - `over`: the conversation is over.
 * - `busy`: other changes kept coming first.
 */
export type GroupRefusal =
  | "not_reachable"
  | "account_left"
  | "group_full"
  | "too_many_added"
  | "no_device"
  | "thread_exists"
  | "thread_closed"
  | "over"
  | "busy";

export type GroupResult =
  | {
      readonly ok: true;
      readonly id: string;
      /**
       * The hub has not confirmed the change yet, and the next `sync` sends it
       * again. It can still fail: a later look at `members` tells.
       */
      readonly waiting: boolean;
    }
  | {
      readonly ok: false;
      readonly error: ApiError | GroupRefusal;
      /** Whom it concerns, as far as that is known. */
      readonly accounts: readonly string[];
    };

const HOUR = 3600;
const DAY = 24 * HOUR;
/** How many packages this device makes at once, and how many are few (protocol section 6.3). */
const PACKAGES = 10;
const FEW_PACKAGES = 5;
/** How often one call starts over because the devices of a conversation changed meanwhile. */
const ROUNDS = 5;
/** The key in front of a sealed photo. */
const KEY_BYTES = 32;
/** A conversation before its first line. */
const EMPTY = { lines: 0, at: null, unread: false, waiting: [] } as const;
const LIVE: readonly ConversationState[] = ["new", "open"];
/** Those into which this device wants to come back once it cannot go on. */
const RETURNS: readonly ConversationState[] = [...LIVE, "behind", "stuck", "restored"];
/**
 * In how many groups one call asks to be added again. The hub counts it with
 * the reads of the queue, 240 a minute, and a person can be in many groups.
 */
const MOST_ASKED = 10;
/** How many devices one commit adds (protocol section 7.5). */
const MOST_ADDED = 32;
const REFUSALS = [
  "not_reachable",
  "account_left",
  "group_full",
  "too_many_added",
  "thread_exists",
  "thread_closed",
] as const;

/** Ends a call that starts or changes a group. */
class Refusal extends Error {
  readonly reason: ApiError | GroupRefusal;
  readonly accounts: readonly string[];

  constructor(reason: ApiError | GroupRefusal, accounts: readonly string[] = []) {
    super("the group stays as it was");
    this.reason = reason;
    this.accounts = accounts;
  }
}

/** As many of `got` as one commit adds. Whose package is left out is asked for again next time. */
function forOneCommit({ got, tried }: Packages): Packages {
  const left = got.slice(MOST_ADDED).map(({ account }) => account);
  if (left.length === 0) return { got, tried };
  const asked = Object.entries(tried).filter(([account]) => !left.includes(account));
  return { got: got.slice(0, MOST_ADDED), tried: Object.fromEntries(asked) };
}

/** What a message answers as the client core takes it: a story has no account. */
function answered(replyTo: MessageRef | StoryRef | null): { id: string; account?: string } | null {
  return replyTo === null || "id" in replyTo ? replyTo : { id: replyTo.story };
}

/** The codes that lead to something else than an error. */
const codeOf = (refused: ApiProblem) =>
  knownCode(refused, [...messagingProblemCodes, "account_suspended"]);

/** An id for a message. */
const newMessage = () => toHex(globalThis.crypto.getRandomValues(new Uint8Array(16)));

const INDEX = "index";
const BACKUP = "backup";

/**
 * The conversations of one device. Calls run one after another. Call `sync`
 * after a start, after `send` and every so often.
 *
 * Several tabs can have the store open: the first write counts, and a tab that
 * loses reads the store again and repeats the operation. Its next `sync` shows
 * what another tab wrote.
 */
export class Messages {
  readonly #options: MessagesOptions;
  readonly #clock: Clock;
  readonly #own: string;
  readonly #device: string;
  readonly #from: OpenMessenger;
  /** The backup of this device's conversations. */
  readonly backup: Pick<MessageBackup, keyof MessageBackup>;
  #open: Messenger | null = null;
  #index: Index = { conversations: [], packages: 0, lastResort: 0, refused: 0 };
  #backup = NO_BACKUP;
  #head: Uint8Array | null = null;
  /** The store may hold something else than this object. */
  #stale = true;
  #last: Promise<unknown> = Promise.resolve();
  /** The conversations whose devices have to be compared with the directory. */
  readonly #due = new Set<string>();
  /**
   * Which devices wait to be added again to which conversation, by the last
   * read of the queue, and from when on this device does it. `Infinity` once it
   * tried: the hourly comparison goes on with it.
   */
  #waits = new Map<string, Map<string, number>>();
  #compareAt = 0;
  /** For each conversation what the hub said last when it refused its request. */
  readonly #refusals = new Map<string, ApiProblem | GroupRefusal>();
  /** What the hub first refused in this call that did not stop it. */
  #failed: ApiProblem | null = null;

  private constructor(options: MessagesOptions, from: OpenMessenger) {
    this.#from = from;
    this.#options = options;
    this.#clock = options.clock ?? systemClock;
    this.#own = options.session.accountText;
    this.#device = toHex(options.session.deviceKeyId);
    this.backup = new MessageBackup(options, {
      step: (run) =>
        this.#alone(async () => {
          await this.#refresh();
          return run();
        }),
      state: () => this.#backup,
      save: (change) => this.#store(() => ({ backup: change(this.#backup) })),
      chats: () => this.#backedUp(),
      others: (id) => this.#others(id),
      lines: (id, from, to) => this.lines(id, from, to),
      messenger: () => this.#messenger,
      standings: () => this.#standings(this.#own),
      merge: (chat, saved) => this.#merge(chat, saved),
      numbering: () => this.#index.numbering ?? 0,
    });
  }

  /**
   * Opens what `store` holds for the device of `session`. The first call loads
   * the messenger, which on the web is a script of its own and can fail to arrive.
   */
  static async open(options: MessagesOptions): Promise<Messages> {
    const messages = new Messages(options, await loadMessenger());
    await messages.#load();
    return messages;
  }

  get conversations(): readonly Conversation[] {
    return this.#index.conversations;
  }

  /** The lines `from` to `to` of a conversation, both included. */
  async lines(id: string, from: number, to: number): Promise<MessageLine[]> {
    const { place, entry } = this.#find(id);
    const count = Math.max(Math.min(to, entry.lines) - from + 1, 0);
    const names = Array.from({ length: count }, (_, i) => this.#lineName(place, from + i));
    const lines = await this.#read(names);
    const over = !LIVE.includes(entry.state);
    return lines.map((line, i) =>
      line.kind === "message" &&
      line.state === "waiting" &&
      (over || !entry.waiting.includes(from + i))
        ? { ...line, state: "late" }
        : line,
    );
  }

  /**
   * The other accounts in a group, or none while it is `new` and once it is
   * over. For one that is `restored` those that its backup names.
   */
  members(id: string): readonly string[] {
    const { state, others = [] } = this.#find(id).entry;
    if (state === "restored") return others;
    return LIVE.includes(state) ? call(() => this.#messenger.accounts(id)) : [];
  }

  /** Starts a direct chat with `account` (hex), or gives the newest that is not over. */
  async start(account: string): Promise<StartResult> {
    const started = await this.#answer(async () => {
      const all = this.#index.conversations;
      const open = all.filter((c) => c.with === account && LIVE.includes(c.state)).at(-1);
      return this.#started(open?.id ?? (await this.#create([account], null)));
    });
    if (started.ok) return started;
    const { error } = started;
    // Nothing else of a `GroupRefusal` happens to two accounts.
    return { ok: false, error: typeof error === "string" ? "not_reachable" : error };
  }

  /**
   * Starts a group with `accounts`, which this account alone changes. One that
   * did not reach the hub is `new` and goes with the next `sync`: another call
   * would start a second one. Fails with a `CryptoError` for fewer than two
   * other accounts and for a name that cannot be sent.
   */
  startGroup(accounts: readonly string[], name: string | null): Promise<GroupResult> {
    return this.#answer(async () => {
      const others = [...new Set(accounts)].filter((account) => account !== this.#own);
      // The hub and the other account would take it for their direct chat.
      if (others.length < 2) throw new CryptoError("invalid_input");
      if (name !== null) call(() => this.#messenger.checkName(name));
      const group = { founder: this.#own, name, full: false };
      const id = await this.#create(others, group);
      // It is written down now, whatever else the hub does not answer.
      await this.#started(id).catch((error: unknown) => {
        if (!(error instanceof Halt)) throw error;
      });
      return { ok: true, id, waiting: this.#find(id).entry.state === "new" };
    });
  }

  /**
   * Opens the thread of `request`, which was accepted: gives the group that this
   * device is in, or starts it if there is none. Whom nobody reaches yet comes
   * in with a later `sync` of any device in it, as does whoever belongs to it
   * from then on. For a group that is there, call it once the list of its
   * people changed.
   */
  openThread(request: string): Promise<GroupResult> {
    return this.#answer(async () => {
      // The welcome can wait in the queue.
      await this.#deliver();
      const { conversations } = this.#index;
      const there = conversations.find(
        ({ group, state }) => group?.thread === request && LIVE.includes(state),
      );
      if (there !== undefined) {
        this.#due.add(there.id);
        return this.#started(there.id);
      }
      const path = { id: request };
      const thread = need(
        await this.#options.client.get("/collaborations/requests/{id}/thread", { path }),
      );
      if (thread.group !== null) {
        const left = thread.people.some((one) => one.account === this.#own && one.left);
        throw new Refusal(left ? "account_left" : "thread_exists");
      }
      if (!thread.open) throw new Refusal("thread_closed");
      this.#messenger.forget(false);
      const others = thread.people.map((one) => one.account).filter((one) => one !== this.#own);
      const listed = await this.#listed([...others, this.#own]);
      const all = forOneCommit(await this.#packages(listed, {}));
      const reached = others.filter((one) => all.got.some(({ account }) => account === one));
      if (reached.length === 0) throw new Refusal("not_reachable", others);
      const group = { founder: null, name: null, thread: request, full: false };
      return this.#started(await this.#create(reached, group, all));
    });
  }

  /** Brings `accounts` into a group that this account founded. They read nothing from before. */
  invite(id: string, accounts: readonly string[]): Promise<GroupResult> {
    let got: readonly Package[] | null = null;
    const missing = () => {
      const there = this.members(id);
      return accounts.filter((account) => !there.includes(account));
    };
    return this.#regroup(
      id,
      () => missing().length === 0,
      async () => {
        // The hub hands out few packages of a device, so another round takes the same.
        got ??= (await this.#reachable(accounts)).got;
        const packages = got.filter(({ account }) => missing().includes(account));
        return this.#operate((messenger, now) =>
          messenger.invite(
            id,
            missing(),
            packages.map(({ data }) => data),
            now,
          ),
        );
      },
    );
  }

  /** Takes `account` out of a group that this account founded. */
  expel(id: string, account: string): Promise<GroupResult> {
    return this.#regroup(
      id,
      () => !this.members(id).includes(account),
      () => this.#operate((messenger, now) => messenger.expel(id, account, now)),
    );
  }

  /**
   * Names a group. The next `sync` tells the members. Gives `false` if the
   * group is over or another account founded it. Fails with a `CryptoError`
   * for a name that cannot be sent.
   */
  rename(id: string, name: string): Promise<boolean> {
    return this.#alone(async () => {
      await this.#refresh();
      call(() => this.#messenger.checkName(name));
      let takes = false;
      await this.#update(id, (entry) => {
        const { group } = entry;
        takes = group?.founder === this.#own && LIVE.includes(entry.state);
        if (!takes || group === null || group.name === name) return {};
        const line = { kind: "name", at: this.#clock(), name } as const;
        return this.#append({ ...entry, group: { ...group, name }, nameDue: true }, line);
      });
      return takes;
    });
  }

  /**
   * Writes a message down for the next `sync` to send, and gives the number of
   * its line, or `null` if the conversation is over. Fails with a
   * `CryptoError` for a text that cannot be sent, such as `too_long`.
   */
  send(
    id: string,
    text: string,
    replyTo: MessageRef | StoryRef | null = null,
  ): Promise<number | null> {
    return this.#alone(async () => {
      await this.#refresh();
      call(() => this.#messenger.check(text));
      return this.#say(id, { text, replyTo });
    });
  }

  /**
   * Seals a photo and writes it down with its caption, which can be empty, for
   * the next `uploadPhotos`. Answers and fails as `send` does, and with
   * `media_type_not_supported` and `over_limit` by the limits of a post. The
   * photo has to be prepared as one of a post is: nothing here takes the place
   * or the camera out of it.
   */
  sendPhoto(
    id: string,
    { bytes, mediaType }: { readonly bytes: Uint8Array; readonly mediaType: string },
    caption = "",
  ): Promise<number | null> {
    return this.#alone(async () => {
      await this.#refresh();
      if (caption !== "") call(() => this.#messenger.check(caption));
      const made = call(() => this.#messenger.enclose(mediaType, bytes));
      const sealed = made.slice(KEY_BYTES);
      const photo = {
        content_id: this.#options.crypto.contentIdText(sealed),
        key: toHex(made.subarray(0, KEY_BYTES)),
        size: bytes.length,
        media_type: mediaType,
        locations: [],
      };
      return this.#say(id, { text: caption, replyTo: null, photo }, sealed);
    });
  }

  async #say(
    id: string,
    said: Pick<MessageOf, "text" | "replyTo" | "photo">,
    sealed?: Uint8Array,
  ): Promise<number | null> {
    const message = newMessage();
    const [kind, account, at] = ["message", this.#own, this.#clock()] as const;
    const line = { kind, id: message, account, at, ...said, state: "waiting" } as const;
    let number: number | null = null;
    await this.#update(id, (entry) => {
      number = LIVE.includes(entry.state) ? entry.lines + 1 : null;
      if (number === null) return {};
      const rows = this.#append({ ...entry, waiting: [...entry.waiting, number] }, line);
      if (said.photo === undefined || sealed === undefined) return rows;
      return { ...rows, sealed: [this.#photoName(said.photo), sealed] };
    });
    return number;
  }

  /**
   * Brings the photos that wait in open conversations to the hub's storage, one
   * after the other, and gives the ones that did not get there. The next `sync`
   * sends the messages. A photo that the hub or its storage refused is a
   * `refused` line then. Any other keeps waiting, and the next call tries it
   * again. Other calls go on meanwhile, but call it once at a time.
   */
  async uploadPhotos(
    options: Pick<DownloadOptions, "signal"> & {
      /** Called as each one starts. */
      readonly onStart?: (id: string, line: number) => void;
    } = {},
  ): Promise<PhotoHalt[]> {
    const { onStart, ...rest } = options;
    const { crypto, client, store, fetch } = this.#options;
    const halts: PhotoHalt[] = [];
    for (const { id, number, photo, over } of await this.#alone(() => this.#photosWaiting())) {
      if (over) {
        await this.#alone(() => this.#uploaded(id, number, photo, { state: "late" }));
        continue;
      }
      const row = this.#photoName(photo);
      const [sealed] = await store.read(this.#device, [row]);
      // Another tab was faster.
      if (sealed == null) continue;
      onStart?.(id, number);
      const sends = fetch !== undefined && { fetch };
      const access = { ...rest, ...sends, crypto, client, clock: this.#clock };
      const there = await uploadSealed(access, id, photo.content_id, sealed);
      if (typeof there === "string") {
        await this.#alone(() => this.#uploaded(id, number, photo, { location: there }));
        continue;
      }
      if (there.kind === "aborted") break;
      if (isFinal(there)) {
        await this.#alone(() => this.#uploaded(id, number, photo, { state: "refused" }));
      }
      const reason = there.kind === "retry" ? there.reason : there.refusal.code;
      halts.push({ id, line: number, reason });
    }
    return halts;
  }

  async #photosWaiting() {
    await this.#refresh();
    const all: { id: string; number: number; photo: MessagePhoto; over: boolean }[] = [];
    for (const [place, { id, state, waiting }] of this.#index.conversations.entries()) {
      const over = !LIVE.includes(state);
      if (state !== "open" && !over) continue;
      const lines = await this.#read(waiting.map((number) => this.#lineName(place, number)));
      for (const [i, number] of waiting.entries()) {
        const line = lines[i];
        const photo = line?.kind === "message" ? line.photo : undefined;
        if (photo?.locations.length === 0) all.push({ id, number, photo, over });
      }
    }
    return all;
  }

  /** Writes down where the photo of a line lies, or why it goes nowhere, and drops the sealed bytes. */
  async #uploaded(
    id: string,
    number: number,
    photo: MessagePhoto,
    now: { readonly location: string } | { readonly state: "refused" | "late" },
  ): Promise<void> {
    await this.#refresh();
    const name = this.#lineName(this.#find(id).place, number);
    const [line] = await this.#read([name]);
    // After a restore another line can have the number. The next call finds the photo again.
    if (line?.kind !== "message" || line.photo?.content_id !== photo.content_id) return;
    await this.#update(id, (entry) => {
      // Another tab sent it meanwhile.
      if (!entry.waiting.includes(number)) return {};
      const sealed = [this.#photoName(photo), null] as const;
      if ("location" in now) {
        const lies = { ...photo, locations: [now.location] };
        return { sealed, lines: [[name, { ...line, photo: lies }]] };
      }
      const waiting = entry.waiting.filter((n) => n !== number);
      const index = this.#with({ ...entry, waiting });
      return { sealed, index, lines: [[name, { ...line, ...now }]] };
    });
  }

  /**
   * The photo of a line, checked against what its sender signed. It is nowhere
   * but in the answer: whoever shows it writes it to no cache. One that waits
   * for its upload comes from the store. Any other is asked for at the
   * providers that the sender named, which see the address of this device: ask
   * the person first where the provider can be somebody's own computer.
   */
  async openPhoto(
    photo: MessagePhoto,
    options: Omit<DownloadOptions, "image" | "crypto">,
  ): Promise<PhotoResult> {
    let sealed: Uint8Array | null | undefined;
    if (photo.locations.length === 0) {
      [sealed] = await this.#options.store.read(this.#device, [this.#photoName(photo)]);
      if (sealed == null) return { ok: false, reason: "not_served", attempts: [] };
    } else {
      const { crypto } = this.#options;
      const got = await downloadSealed(photo, { ...options, crypto });
      if (!got.ok) return got;
      sealed = got.bytes;
    }
    try {
      const bytes = this.#messenger.reveal(JSON.stringify(photo), sealed);
      return { ok: true, bytes, mediaType: photo.media_type };
    } catch {
      return { ok: false, reason: "damaged" };
    }
  }

  /**
   * `lines` of a conversation as a report names them to the hub (moderation
   * protocol, section 1.3), and nothing else of the conversation. That of a
   * photo holds the key that opens it at its provider. `null` if
   * nobody can report one of them, see `evidence`.
   */
  reported(lines: readonly MessageLine[]): Schemas["ReportedMessage"][] | null {
    const messages = lines.flatMap((line) => {
      if (line.kind !== "message" || line.id === null || line.text === null) return [];
      const { id, text, replyTo, at, evidence } = line;
      if (evidence == null) return [];
      try {
        const to = answered(replyTo);
        const plaintext =
          evidence.plaintext ?? this.#messenger.plaintext(id, text, to?.id, to?.account);
        return [{ ...evidence, received_at: at, plaintext }];
      } catch {
        // The format has no such text, so nobody signed it.
        return [];
      }
    });
    return messages.length === lines.length ? messages : null;
  }

  /** The person saw the lines of a conversation up to number `lines`. */
  seen(id: string, lines: number): Promise<void> {
    return this.#alone(async () => {
      await this.#refresh();
      const { entry } = this.#find(id);
      if (!entry.unread || lines < entry.lines) return;
      await this.#update(id, (now) => ({
        index: this.#with({ ...now, unread: now.unread && lines < now.lines }),
      }));
    });
  }

  /** Ends an open conversation for both accounts. The next `sync` tells the hub. */
  end(id: string): Promise<void> {
    return this.#alone(async () => {
      await this.#refresh();
      if (this.#find(id).entry.state !== "open") return;
      const left = () => ({ index: this.#with({ ...this.#find(id).entry, state: "left" }) });
      const done = await this.#operate((messenger, now) => messenger.leave(id, now), left);
      if (done === null) await this.#move(id, "left");
    });
  }

  /**
   * Reads what came, sends what waits, follows the devices of the accounts and
   * keeps key packages at the hub. Gives the first error, or `null`: a refusal
   * for one conversation does not stop the others.
   */
  sync(): Promise<ApiError | null> {
    return this.#alone(async () => {
      await this.#refresh();
      return this.#deliver();
    }).catch(errorOf);
  }

  /** The conversations with a message. */
  #backedUp(): BackupChat[] {
    return this.#index.conversations.flatMap(({ state, waiting, lines, ...entry }) => {
      if (entry.at === null) return [];
      const upto = LIVE.includes(state) ? Math.min(lines, ...waiting.map((n) => n - 1)) : lines;
      return [{ ...entry, upto }];
    });
  }

  /** The other accounts in a group, also in one that is over, as far as this device still knows them. */
  #others(id: string): string[] {
    try {
      return this.#messenger.accounts(id);
    } catch {
      return [...(this.#find(id).entry.others ?? [])];
    }
  }

  /** Puts the lines of backups among those that the conversation has, in one write. */
  async #merge(chat: SavedChat, saved: readonly MessageLine[][]): Promise<void> {
    const { id, group } = chat;
    for (;;) {
      await this.#load();
      const { conversations } = this.#index;
      const known = conversations.findIndex((one) => one.id === id);
      const there = conversations[known];
      const place = there === undefined ? conversations.length : known;
      const names = (count: number) =>
        Array.from({ length: count }, (_, i) => this.#lineName(place, i + 1));
      const own = await this.#read(names(there?.lines ?? 0));
      const lines = mergeLines([own, ...saved]);
      if (lines.length === own.length) return;
      const common = { ...EMPTY, id, state: "restored" } as const;
      const fresh: Entry =
        group === null
          ? { ...common, with: chat.with ?? "", group }
          : {
              ...common,
              with: null,
              group: { founder: null, name: group.name, full: false },
              others: group.others,
            };
      // Another line can be the last one now.
      const { hidden: _, ...before } = there ?? fresh;
      const at = lines.filter(({ kind }) => kind === "message").at(-1)?.at ?? null;
      const waiting = before.waiting.flatMap((number) => {
        const line = own[number - 1];
        return line === undefined ? [] : [lines.indexOf(line) + 1];
      });
      const index = this.#with({ ...before, lines: lines.length, waiting, at });
      const rows = {
        index: { ...index, numbering: (index.numbering ?? 0) + 1 },
        lines: names(lines.length).flatMap((name, i) => {
          const line = lines[i];
          return line === undefined ? [] : [[name, line] as const];
        }),
        backup: { ...this.#backup, full: [], done: {}, saved: {} },
      };
      if (await this.#write(this.#head, new Map(), rows)) return;
    }
  }

  /** Runs a call of the app that starts or changes a conversation. */
  #answer(run: () => Promise<GroupResult>): Promise<GroupResult> {
    return this.#alone(async () => {
      await this.#refresh();
      return run();
    }).catch((error: unknown) => {
      if (error instanceof Refusal) {
        return { ok: false, error: error.reason, accounts: error.accounts };
      }
      if (error instanceof Halt) return { ok: false, error: error.error, accounts: [] };
      throw error;
    });
  }

  /** Makes a conversation with `accounts`, and gives its id. The hub does not know it yet. */
  async #create(
    accounts: readonly string[],
    group: Group | null,
    packages?: Packages,
  ): Promise<string> {
    if (packages === undefined) this.#messenger.forget(false);
    const { got, tried } = packages ?? (await this.#reachable([...accounts, this.#own]));
    const [account = ""] = accounts;
    const made = await this.#operate<string>(
      (messenger, now) => {
        const data = got.map((one) => one.data);
        return messenger.create([...accounts], group !== null, data, now);
      },
      (id) => {
        const who = group === null ? { with: account, group } : { with: null, group };
        const nameDue = group !== null && group.name !== null;
        return { index: this.#with({ ...EMPTY, ...who, id, state: "new", nameDue, tried }) };
      },
    );
    if (made === null) throw new Refusal("not_reachable");
    return made.outcome;
  }

  /** Whether the hub took the conversation `id`. */
  async #started(id: string): Promise<GroupResult> {
    const error = await this.#deliver();
    const { state } = this.#find(id).entry;
    if (state === "refused") throw new Refusal(this.#refusals.get(id) ?? "not_reachable");
    return state === "new" && error !== null
      ? { ok: false, error, accounts: [] }
      : { ok: true, id, waiting: state === "new" };
  }

  /**
   * Has the hub take the commit that `make` makes, until the group is as `done`
   * says: a commit of another member can come first and void it. One that the
   * hub does not answer stays with the messenger and goes out later.
   */
  #regroup(id: string, done: () => boolean, make: () => Promise<unknown>): Promise<GroupResult> {
    return this.#answer(async () => {
      const request = () => call(() => this.#messenger.request(id));
      let made: string | null = null;
      for (let round = 0; ; round++) {
        this.#refusals.delete(id);
        const halted = await this.#deliver().then(() => null, errorOf);
        if (made !== null && request() === made) return { ok: true, id, waiting: true };
        // The commit that takes the last one out also ends the group.
        if (made !== null && done()) return { ok: true, id, waiting: false };
        if (this.#find(id).entry.state !== "open") throw new Refusal("over");
        if (done()) return { ok: true, id, waiting: false };
        const refusal = this.#refusals.get(id);
        if (refusal !== undefined) throw new Refusal(refusal);
        // An earlier change waits, and no other one goes out before it.
        if (this.#request(id) !== null) throw new Refusal(halted ?? this.#failed ?? "busy");
        if (halted !== null) throw new Halt(halted);
        if (round === ROUNDS) throw new Refusal("busy");
        if ((await make()) === null) throw new Refusal("not_reachable");
        made = request();
      }
    });
  }

  /** Key packages of the devices of `accounts`. Refuses, and names whom the hub gives none of. */
  async #reachable(accounts: readonly string[]): Promise<Packages> {
    const all = await this.#packages(await this.#listed(accounts), {});
    const without = accounts.filter(
      (account) => account !== this.#own && all.got.every((one) => one.account !== account),
    );
    if (without.length > 0) throw new Refusal("not_reachable", without);
    return all;
  }

  #alone<T>(run: () => Promise<T>): Promise<T> {
    const done = this.#last.then(run);
    this.#last = done.catch(() => {});
    return done;
  }

  async #deliver(): Promise<ApiError | null> {
    this.#failed = null;
    const now = this.#clock();
    if (now >= this.#compareAt) {
      this.#messenger.forget(true);
      await this.#stock(now);
      for (const { id } of this.#index.conversations) this.#due.add(id);
      this.#compareAt = now + HOUR;
    }
    for (let round = 0; round < ROUNDS; round++) {
      // To its end before any commit goes out: it can hold an earlier one.
      const behind = await this.#receive();
      if (round === 0) await this.#return(behind);
      const changed = await this.#each((id) => this.#change(id));
      const again = await this.#each((id) => this.#transmit(id));
      if (!changed && !again) break;
    }
    return this.#failed;
  }

  /** Runs `step` for each conversation. Says whether one of them asks for another round. */
  async #each(step: (id: string) => Promise<boolean>): Promise<boolean> {
    let again = false;
    for (const { id } of this.#index.conversations) {
      again = (await step(id).catch((error: unknown) => this.#note(error))) || again;
    }
    return again;
  }

  /** Whether one of the accounts of a group is among `blocked`. */
  #meets(id: string, blocked: readonly string[]): boolean {
    return call(() => this.#messenger.accounts(id)).some((account) => blocked.includes(account));
  }

  /** Keeps a refusal of the hub for the end of the call. Any other error ends it. */
  #note(error: unknown): false {
    if (!(error instanceof Halt && error.error instanceof ApiProblem)) throw error;
    this.#failed ??= error.error;
    return false;
  }

  /**
   * Publishes new key packages every five days, as they last seven, and when
   * few are left. After a refusal it waits a day, as each package that it makes
   * leaves private keys in the store.
   */
  async #stock(now: number): Promise<void> {
    const { client } = this.#options;
    if (Math.abs(now - this.#index.refused) < DAY) return;
    const stock = need(await client.get("/messaging/key-packages"));
    const own = stock.devices.find((device) => device.device_key_id === this.#device);
    const batch: Schemas["PublishKeyPackageEntry"][] = [];
    const make = async (last_resort: boolean, count: number) => {
      for (let i = 0; i < count; i++) {
        const done = await this.#operate<null, string>((m, at) => m.prepare(last_resort, at));
        if (done === null) return false;
        batch.push({ data: done.result, last_resort });
      }
      return count > 0;
    };
    const old = own?.last_resort !== true || now >= this.#index.lastResort + 30 * DAY;
    const lastResort = await make(true, old ? 1 : 0);
    const regular = now >= this.#index.packages + 5 * DAY ? 0 : (own?.regular ?? 0);
    await make(false, regular < FEW_PACKAGES ? PACKAGES - regular : 0);
    if (batch.length === 0) return;
    const answer = await client.post("/messaging/key-packages", { body: { key_packages: batch } });
    // A device whose packages the hub refuses, such as an eleventh one or one
    // with a wrong clock, still reads and sends.
    const taken = problem(answer) === null;
    if (taken && lastResort) await this.#operate((m, at) => m.replaced(at));
    await this.#store(() => {
      const { packages, lastResort: last, refused } = this.#index;
      const times = {
        packages: taken && batch.some((made) => !made.last_resort) ? now : packages,
        lastResort: taken && lastResort ? now : last,
        refused: taken ? refused : now,
      };
      return { index: { ...this.#index, ...times } };
    });
  }

  /**
   * Processes the queue to its end, and acknowledges what is stored. Gives the
   * groups in which the hub says that this device fell behind.
   */
  async #receive(): Promise<readonly string[]> {
    const { client } = this.#options;
    let overtaken: number | null = null;
    for (;;) {
      const page = need(await client.get("/messaging/queue"));
      const { entries, fell_behind } = page;
      // A hub from before section 7.7 names nobody.
      this.#watch(page.waiting ?? []);
      if (entries.length === 0 && fell_behind.length === 0) return [];
      this.#messenger.forget(false);
      const blocked = entries.some((entry) => this.#minds(entry)) ? await this.#blocked() : [];
      for (const id of fell_behind) {
        const news = () => this.#lose(id, "behind") !== this.#index;
        if (news()) await this.#store(() => ({ index: this.#lose(id, "behind") }));
      }
      let last: number | null = null;
      for (const entry of entries) {
        const path = { number: entry.number };
        let tree: string | undefined;
        if (entry.kind === "welcome") {
          const answer = await client.get("/messaging/queue/{number}/tree", { path });
          // A later commit overtook this welcome: the next page is without it.
          const gone = overtaken === entry.number ? [] : ["welcome_not_found"];
          tree = need(answer, ...gone)?.tree;
          if (tree === undefined) {
            overtaken = entry.number;
            break;
          }
        }
        await this.#take(entry, tree, blocked);
        last = entry.number;
      }
      if (last !== null) {
        need(await client.delete("/messaging/queue/{number}", { path: { number: last } }));
      } else if (entries.length === 0) return fell_behind;
    }
  }

  /**
   * The index once this device cannot go on in the group `id`. One that the
   * person left, or that ended in another way, stays as it is.
   */
  #lose(id: string, state: "behind" | "stuck"): Index {
    const there = this.#index.conversations.find((c) => c.id === id);
    if (there !== undefined && !RETURNS.includes(there.state)) return this.#index;
    const live = there !== undefined && LIVE.includes(there.state);
    if (!live && this.#index.lost?.[id] !== undefined) return this.#index;
    const index = live ? this.#with({ ...there, state }) : this.#index;
    return { ...index, lost: { [id]: 0, ...index.lost } };
  }

  /**
   * Asks to be added again to each group in which this device cannot go on. The
   * queue is read to its end by then: the hub drops what waits there for the
   * group. It asks once more after a day, in case the hub forgot. `behind` are
   * the groups in which the hub says that it fell behind.
   */
  async #return(behind: readonly string[]): Promise<void> {
    const now = this.#clock();
    const lost = Object.entries(this.#index.lost ?? {}).filter(([, from]) => from <= now);
    for (const [id] of lost.slice(0, MOST_ASKED)) {
      const path = { group: id };
      const answer = await this.#options.client.post("/messaging/groups/{group}/lost", { path });
      const refused = problem(answer);
      const gone = refused?.is("not_a_member") === true;
      // The hub takes it once a day for a group.
      const wait = refused === null || gone ? DAY : HOUR;
      await this.#store(() => {
        const { [id]: _, ...others } = this.#index.lost ?? {};
        const lost = gone && !behind.includes(id) ? others : { ...others, [id]: now + wait };
        const there = this.#index.conversations.find((c) => c.id === id);
        // Another device of the account left, or a commit took this one out.
        const over = gone && (there?.state === "behind" || there?.state === "stuck");
        return {
          index: { ...(over ? this.#with({ ...there, state: "ended" }) : this.#index), lost },
        };
      });
      if (refused === null || gone) continue;
      if (refused.status === 429) return;
      this.#note(new Halt(refused));
    }
  }

  /**
   * Notes which devices wait to be added again to an open conversation. All
   * members read of them at once, and each would take a key package. So this
   * device waits up to a minute, and acts only on one that still waits then.
   */
  #watch(waiting: Schemas["QueuePage"]["waiting"]): void {
    const now = this.#clock();
    const before = this.#waits;
    this.#waits = new Map();
    for (const { group_id: id, device_key_id: device } of waiting) {
      if (!this.#index.conversations.some((c) => c.id === id && c.state === "open")) continue;
      const devices = this.#waits.get(id) ?? new Map<string, number>();
      const [pause = 0] = globalThis.crypto.getRandomValues(new Uint8Array(1));
      const from = before.get(id)?.get(device) ?? now + 1 + (pause % 60);
      if (from <= now) this.#due.add(id);
      this.#waits.set(id, devices.set(device, from));
    }
  }

  /** Whether a block of this account changes what becomes of an entry. */
  #minds({ kind, group, group_id: id }: Schemas["QueueEntry"]): boolean {
    const known = this.#index.conversations.find((c) => c.id === id);
    // The welcome of a group whose messages follow it can be on the same page.
    return group !== undefined || (kind === "message" && known?.with === null);
  }

  /** The accounts that this one blocks. */
  async #blocked(): Promise<string[]> {
    const { client } = this.#options;
    const all: string[] = [];
    let cursor: string | null | undefined;
    do {
      const query = { limit: 100, ...(cursor && { cursor }) };
      const page = need(await client.get("/social/blocks", { query }));
      all.push(...page.accounts.map(({ account }) => account));
      cursor = page.next_cursor;
    } while (cursor);
    return all;
  }

  /** Processes an entry, and stores what it led to in the same write. */
  async #take(
    entry: Schemas["QueueEntry"],
    tree: string | undefined,
    blocked: readonly string[],
  ): Promise<void> {
    const { group_id: id, received_at: at, sender } = entry;
    const json = JSON.stringify(entry);
    /** The line that `account`, which this one blocks, wrote. */
    const hide = (there: Entry, account: string) =>
      there.hidden === account
        ? {}
        : this.#append({ ...there, hidden: account }, { kind: "hidden", at, account });
    const done = await this.#operate<Outcome>(
      (messenger, now) => messenger.process(json, tree, now),
      (outcome) => {
        const there = this.#index.conversations.find((c) => c.id === id);
        // The commit that brought the welcome took this device's old place.
        if (entry.kind === "welcome" && outcome.kind === "refused") {
          return { index: this.#lose(id, "stuck") };
        }
        if (outcome.kind === "joined") {
          const founder = entry.group?.founder ?? there?.group?.founder ?? null;
          // Of a group that it knows, the device does not take the hub's word for this.
          const heard = there === undefined || there.state === "restored";
          const thread = (heard ? entry.group?.thread : undefined) ?? there?.group?.thread;
          const who =
            outcome.with === null
              ? { with: null, group: { founder, name: null, thread, full: false } }
              : { with: outcome.with, group: null };
          // Somebody brought it to a person it blocks (protocol section 7.2).
          const met = entry.group?.invited === true && this.#meets(id, blocked);
          const state = met ? "left" : "open";
          // Of one that was over: who is in there now is not who was when the person wrote.
          const waiting = there !== undefined && LIVE.includes(there.state) ? there.waiting : [];
          // A backup says neither who founded a group nor whose thread it is.
          const known = there?.group && { ...there, group: { ...there.group, founder, thread } };
          const before = known ?? there ?? { ...EMPTY, ...who, id };
          const { [id]: _, ...lost } = this.#index.lost ?? {};
          return { index: { ...this.#with({ ...before, state, met, waiting }), lost } };
        }
        if (there === undefined) return {};
        if (there.met && (outcome.kind === "message" || outcome.kind === "name")) return {};
        switch (outcome.kind) {
          case "message": {
            const { id: message, reply_to: replyTo, ...said } = outcome;
            const account = sender?.account ?? there.with ?? "";
            if (there.group !== null && blocked.includes(account)) return hide(there, account);
            const from = { id: message, account, at, replyTo };
            return this.#append(there, { ...said, ...from, state: "received" });
          }
          case "name": {
            const { name } = outcome;
            const { group } = there;
            // The messenger checked that this account signed it.
            const founders = group !== null && sender?.account === group.founder;
            if (!founders || group.name === name) return {};
            if (blocked.includes(sender.account)) return hide(there, sender.account);
            return this.#append(
              { ...there, group: { ...group, name } },
              { kind: "name", at, name },
            );
          }
          case "changed": {
            const { came, went } = outcome;
            if (there.state !== "open") return {};
            // One that comes back changes nothing for the person.
            const among = (devices: MessageDevice[]) => (one: MessageDevice) =>
              devices.some(({ device }) => device === one.device);
            const added = outcome.added.filter((one) => !among(outcome.removed)(one));
            const removed = outcome.removed.filter((one) => !among(outcome.added)(one));
            const { group } = there;
            // Who comes has no key of the message that brought the name.
            const comes = outcome.added.length > 0;
            const names = group?.founder === this.#own && group.name !== null && comes;
            // Whoever comes back is asked for at once.
            const tried = Object.entries(there.tried ?? {}).filter(([one]) => !went.includes(one));
            const now = {
              ...there,
              tried: Object.fromEntries(tried),
              ...(names && { nameDue: true }),
            };
            if (added.length + removed.length === 0) return { index: this.#with(now) };
            return this.#append(now, { kind: "devices", at, added, removed, came, went });
          }
          case "stuck":
            return { index: this.#lose(id, "stuck") };
          case "ended": {
            const left = there.state === "left" || entry.kind === "leave";
            return { index: this.#with({ ...there, state: left ? "left" : "ended" }) };
          }
          case "devices_go": {
            const gone = entry.kind === "leave" || entry.kind === "account_deleted";
            if (!gone || there.group !== null || there.state !== "open") return {};
            return { index: this.#with({ ...there, state: "gone" }) };
          }
          // No line says so yet (protocol section 8.10).
          case "left_out":
          case "repeated":
          case "refused":
            return {};
        }
      },
    );
    const { kind } = done?.outcome ?? {};
    // A commit that came before a leave of this account voids it.
    const now = this.#index.conversations.find((c) => c.id === id)?.state;
    const voids = (kind === "changed" || kind === "joined") && now === "left";
    if (kind === "devices_go" || voids) this.#due.add(id);
  }

  /** Sends what changes a conversation. Says whether the queue has to be read again. */
  async #change(id: string): Promise<boolean> {
    const { client } = this.#options;
    // The state now: another tab may have moved it on since the call began.
    const { state, group } = this.#find(id).entry;
    // A thread waits for whoever comes next: the hub knows no other group for it.
    const ends = group !== null && group.thread === undefined;
    if (state === "open" && ends && this.members(id).length === 0) {
      this.#due.add(id);
      await this.#move(id, "gone");
      return true;
    }
    const over = state === "left" || state === "gone";
    if (!over && !LIVE.includes(state)) return false;
    let request = this.#request(id);
    if (request === null && state === "new") await this.#move(id, "refused");
    if (request === null && state !== "new" && this.#due.has(id)) {
      if (over) await this.#settle(id, [], state === "left");
      else await this.#compare(id);
      request = this.#request(id);
    }
    if (request === null) return false;
    const path = { group: id };
    const answer =
      "create" in request
        ? await client.post("/messaging/groups", {
            body: { ...request.create, thread: group?.thread ?? null },
          })
        : "commit" in request
          ? await client.post("/messaging/groups/{group}/commits", { path, body: request.commit })
          : await client.post("/messaging/groups/{group}/leave", { path, body: request.leave });
    const refused = problem(answer);
    const code = refused === null ? undefined : (codeOf(refused) ?? "unknown");
    await this.#operate((messenger, now) => messenger.answered(id, code, now));
    const queued = code === undefined || code === "epoch_conflict" || code === "fell_behind";
    if (refused === null || queued) return true;
    if (this.#request(id) !== null) throw new Halt(refused);
    this.#refusals.set(id, REFUSALS.find((reason) => refused.is(reason)) ?? refused);
    return true;
  }

  #request(id: string): Request {
    return JSON.parse(call(() => this.#messenger.request(id)));
  }

  /**
   * Makes the commit by which the devices that have to go leave and those that
   * the directory lists come, also one that waits to be added again. The hub
   * hands out two packages of a device a day, and its answer leaves out devices
   * without saying so. So the devices of an account that are missing are asked
   * for once a day, and at once when one of them begins to wait. An answer
   * without any package, as during a block, used up none: the next hourly
   * comparison asks for that account again, and after each such answer it takes
   * twice as long, up to a day, as the hub counts the requests. Those who belong to a thread
   * and are not in it come the same way. If the hub does not say who they are,
   * the others still go.
   */
  async #compare(id: string): Promise<void> {
    const { entry } = this.#find(id);
    const there = call(() => this.#messenger.devices(id));
    const members = call(() => this.#messenger.accounts(id));
    const listed = await this.#listed([...members, this.#own]);
    try {
      const guests = (await this.#belong(entry)).filter((one) => !members.includes(one));
      listed.push(...(await this.#listed(guests)));
    } catch (error) {
      this.#note(error);
    }
    // One that waits has a place, which the commit that adds it takes away.
    const waits = this.#waits.get(id);
    const missing = listed.filter(({ device }) => !there.includes(device) || waits?.has(device));
    let before = entry.tried ?? {};
    for (const { account, device } of missing) {
      if ((waits?.get(device) ?? Number.POSITIVE_INFINITY) === Number.POSITIVE_INFINITY) continue;
      waits?.set(device, Number.POSITIVE_INFINITY);
      const { [account]: _, ...others } = before;
      before = others;
    }
    let packages: readonly Package[] = [];
    try {
      const { got, tried } = forOneCommit(await this.#packages(missing, before));
      packages = got;
      if (tried !== before) {
        await this.#update(id, (now) => ({ index: this.#with({ ...now, tried }) }));
      }
    } catch (error) {
      // Such as `rate_limited`: the next comparison asks again.
      this.#note(error);
    }
    // Devices that cannot come in must not hold up those that have to go.
    let full = false;
    const done = await this.#settle(id, packages).catch((error: unknown) => {
      full = error instanceof Refusal && error.reason === "group_full";
      if (!full) throw error;
      return false;
    });
    if (!done) await this.#settle(id, []);
    // Packages that the hub did not give say nothing about the room.
    if (packages.length === 0 && missing.length > 0) return;
    await this.#update(id, (now) =>
      now.group === null || now.group.full === full
        ? {}
        : { index: this.#with({ ...now, group: { ...now.group, full } }) },
    );
  }

  /** The other accounts that the hub names for the thread of a group and that did not leave. */
  async #belong({ group }: Entry): Promise<string[]> {
    if (group?.thread === undefined) return [];
    const path = { id: group.thread };
    const answer = await this.#options.client.get("/collaborations/requests/{id}/thread", { path });
    // Not found: this account belongs to it no more, and a notice will say so.
    const people = need(answer, "request_not_found")?.people ?? [];
    return people.flatMap(({ account, left }) => (left || account === this.#own ? [] : account));
  }

  /** Makes the request that a conversation needs, if any. Says whether it could. */
  async #settle(id: string, packages: readonly Package[], leaves = false): Promise<boolean> {
    const data = packages.map((one) => one.data);
    const accounts = new Set(packages.map(({ account }) => account));
    accounts.delete(this.#own);
    const brings = [...accounts].some((account) => !this.#others(id).includes(account));
    const done = await this.#operate((m, now) => {
      // The core does not know yet that this account leaves if it joined beside a blocked one.
      if (leaves) return m.leave(id, now);
      return brings ? m.invite(id, [...accounts], data, now) : m.refresh(id, data, now);
    });
    this.#due.delete(id);
    return done !== null;
  }

  /**
   * Sends what waits, but for a photo that is not uploaded yet. Says whether
   * some still does and the queue has to be read again.
   */
  async #transmit(id: string): Promise<boolean> {
    const { place, entry } = this.#find(id);
    if (entry.state !== "open") return false;
    const name = entry.group?.name ?? null;
    if (entry.nameDue === true && name !== null) {
      const taken = await this.#hand(id, (messenger, now) =>
        messenger.encryptName(id, newMessage(), name, now),
      );
      if (typeof taken === "boolean") return taken;
      await this.#update(id, (now) =>
        now.group?.name === name ? { index: this.#with({ ...now, nameDue: false }) } : {},
      );
    }
    const { numbering } = this.#index;
    for (const number of entry.waiting) {
      const row = this.#lineName(place, number);
      const [line] = await this.#read([row]);
      // After a restore in another tab another line can have the number.
      if (line?.kind !== "message" || line.state !== "waiting") continue;
      const { id: message, text, replyTo, photo } = line;
      if (photo?.locations.length === 0) continue;
      const to = answered(replyTo);
      const state = await this.#hand(id, (messenger, now) =>
        photo === undefined
          ? messenger.encrypt(id, message ?? "", text ?? "", to?.id, to?.account, now)
          : messenger.attach(id, message ?? "", JSON.stringify(photo), text ?? "", now),
      );
      if (typeof state === "boolean") return state;
      if (state === "refused" && photo !== undefined) {
        // Nobody will see it, so the hub need not keep it.
        const path = { content_id: photo.content_id };
        const { client } = this.#options;
        need(
          await client.delete("/media/attachments/{content_id}", { path }),
          "attachment_not_found",
        );
      }
      let moved = false;
      await this.#update(id, (now) => {
        moved = this.#index.numbering !== numbering;
        if (moved) return {};
        const waiting = now.waiting.filter((n) => n !== number);
        return { index: this.#with({ ...now, waiting }), lines: [[row, { ...line, state }]] };
      });
      // It goes out once more with the same id, and nobody sees it twice.
      if (moved) return true;
    }
    return false;
  }

  /**
   * Encrypts a message and hands it to the hub. If it has to wait instead,
   * says whether the queue has to be read again for it.
   */
  async #hand(
    id: string,
    encrypt: (messenger: Messenger, now: bigint) => string,
  ): Promise<"sent" | "refused" | boolean> {
    const made = await this.#operate<null, string>(encrypt);
    if (made === null) {
      if (this.members(id).length === 0) return false;
      // A device has to go first, or no other account has one left.
      const fresh = !this.#due.has(id);
      this.#due.add(id);
      return fresh;
    }
    const answer = await this.#options.client.post("/messaging/groups/{group}/messages", {
      path: { group: id },
      body: { message: made.result },
    });
    const refused = problem(answer);
    if (refused === null) return "sent";
    const code = codeOf(refused);
    if (code === "stale_epoch" || code === "future_epoch" || code === "fell_behind") return true;
    // The queue will say that the account is no longer in there.
    if (code === "not_a_member") return false;
    if (code !== "not_reachable" && code !== "thread_closed") throw new Halt(refused);
    return "refused";
  }

  /** The other devices of `accounts` that the directory lists as active. */
  async #listed(accounts: readonly string[]): Promise<MessageDevice[]> {
    const all: MessageDevice[] = [];
    for (const account of accounts) {
      const listed = () => call(() => this.#messenger.listed(account));
      if (listed() === undefined) await this.#ask(account);
      for (const device of listed() ?? []) all.push({ account, device });
    }
    return all.filter(({ device }) => device !== this.#device);
  }

  /**
   * Key packages of `missing`, as far as the hub hands them out, from each
   * account that `before` does not say to wait for, and what that is now.
   */
  async #packages(missing: readonly MessageDevice[], before: Tried): Promise<Packages> {
    const all: Package[] = [];
    let tried = before;
    for (const account of new Set(missing.map((device) => device.account))) {
      const devices = missing.filter((d) => d.account === account).map(({ device }) => device);
      const last = before[account];
      const now = this.#clock();
      const asked = devices.every((device) => last?.devices.includes(device));
      if (asked && now < (last?.again ?? 0)) continue;
      const path = { account };
      const answer = await this.#options.client.get("/messaging/key-packages/{account}", { path });
      const got = need(answer).key_packages;
      const wait = got.length > 0 ? 0 : Math.min(2 * (last?.wait || HOUR / 2), DAY);
      // By the time of the comparison, so that the one after `wait` is not a moment too early.
      const again = wait > 0 ? this.#compareAt - HOUR + wait : now + DAY;
      for (const { device_key_id: device, data } of got) {
        if (devices.includes(device)) all.push({ account, device, data });
      }
      tried = { ...tried, [account]: { devices, again, wait } };
    }
    return { got: all, tried };
  }

  /** Hands the directory's answer for `account` to the messenger. */
  async #ask(account: string): Promise<void> {
    this.#messenger.learn(account, await this.#standings(account));
  }

  #standings(account: string): Promise<string> {
    const { client, viewer } = this.#options;
    return accountStandings(client, viewer, account);
  }

  get #messenger(): Messenger {
    if (this.#open === null) throw new CryptoError("unexpected");
    return this.#open;
  }

  #find(id: string): { readonly place: number; readonly entry: Entry } {
    const place = this.#index.conversations.findIndex((c) => c.id === id);
    const entry = this.#index.conversations[place];
    if (entry === undefined) throw new CryptoError("invalid_input");
    return { place, entry };
  }

  /** The name does not tell the store which conversation has the line. */
  #lineName(place: number, line: number): string {
    return MESSAGE + this.#messenger.hide(`${place}-${line}`);
  }

  /** Sorts among the lines, so no tab loads it with its start. */
  #photoName(photo: MessagePhoto): string {
    return MESSAGE + this.#messenger.hide(`photo-${photo.content_id}`);
  }

  /** The index with `entry` in the place of its conversation, or as the last one. */
  #with(entry: Entry): Index {
    const all = [...this.#index.conversations];
    const place = all.findIndex((c) => c.id === entry.id);
    all[place === -1 ? all.length : place] = entry;
    return { ...this.#index, conversations: all };
  }

  #append({ hidden, ...entry }: Entry, line: MessageLine): Rows {
    const lines = entry.lines + 1;
    const { place } = this.#find(entry.id);
    const last = line.kind === "message" ? { at: line.at, unread: line.account !== this.#own } : {};
    return {
      index: this.#with({ ...entry, lines, ...last, ...(line.kind === "hidden" && { hidden }) }),
      lines: [[this.#lineName(place, lines), line]],
    };
  }

  #move(id: string, state: ConversationState): Promise<void> {
    return this.#update(id, (entry) => ({ index: this.#with({ ...entry, state }) }));
  }

  /** Writes `rows` of the conversation as it is then. */
  #update(id: string, rows: (entry: Entry) => Rows): Promise<void> {
    return this.#store(() => rows(this.#find(id).entry));
  }

  async #store(rows: () => Rows): Promise<void> {
    do await this.#load();
    while (!(await this.#write(this.#head, new Map(), rows())));
  }

  /**
   * Runs an operation of the messenger, writes its changes with `rows`, and
   * gives its outcome and its result, or `null` if the messenger refuses. Fails
   * with a `Refusal` if the messenger says why it does not change a group.
   */
  async #operate<O, R = null>(
    run: (messenger: Messenger, now: bigint) => string,
    rows: (outcome: O) => Rows = () => ({}),
  ): Promise<{ readonly outcome: O; readonly result: R } | null> {
    for (;;) {
      await this.#load();
      const messenger = this.#messenger;
      const answer: { ask: string } | { refused: GroupRefusal } | { outcome: O } | null =
        JSON.parse(call(() => run(messenger, BigInt(this.#clock()))));
      if (answer === null) return null;
      if ("refused" in answer) throw new Refusal(answer.refused);
      if ("ask" in answer) {
        await this.#ask(answer.ask);
        continue;
      }
      const { outcome } = answer;
      if (await this.#write(this.#head, this.#changes(messenger), rows(outcome))) {
        return { outcome, result: JSON.parse(call(() => messenger.saved())) };
      }
    }
  }

  #changes(messenger: Messenger): Map<string, Uint8Array | null> {
    const names = call(() => messenger.changes());
    return new Map(names.map((name) => [name, messenger.change(name) ?? null]));
  }

  /** Writes all of it if the store still has the head `expected`. */
  async #write(
    expected: Uint8Array | null,
    changes: Map<string, Uint8Array | null>,
    { index, lines = [], backup, sealed }: Rows,
  ): Promise<boolean> {
    const put = (name: string, value: unknown) =>
      changes.set(
        name,
        call(() => this.#messenger.seal(name, JSON.stringify(value))),
      );
    for (const [name, line] of lines) put(name, line);
    if (sealed !== undefined) changes.set(...sealed);
    if (index !== undefined) put(INDEX, index);
    if (backup !== undefined) put(BACKUP, backup);
    if (changes.size === 0) return true;
    const head = globalThis.crypto.getRandomValues(new Uint8Array(16));
    changes.set(HEAD, head);
    // Until the store said that it wrote, nobody knows what it holds.
    this.#stale = true;
    if (!(await this.#options.store.write(this.#device, expected, changes))) return false;
    this.#stale = false;
    this.#head = head;
    if (index !== undefined) this.#index = index;
    if (backup !== undefined) this.#backup = backup;
    return true;
  }

  async #read(names: readonly string[]): Promise<MessageLine[]> {
    const rows = await this.#options.store.read(this.#device, names);
    return rows.flatMap((row, i) => (row === null ? [] : [this.#unseal(names[i] ?? "", row)]));
  }

  #unseal<T>(name: string, row: Uint8Array): T {
    return JSON.parse(call(() => this.#messenger.unseal(name, row)));
  }

  /** Before a call of the app: takes over what another tab wrote. */
  async #refresh(): Promise<void> {
    const [head = null] = await this.#options.store.read(this.#device, [HEAD]);
    this.#stale ||= !sameHead(head, this.#head);
    await this.#load();
  }

  /** Reads the store again if it may hold something else than this object. */
  async #load(): Promise<void> {
    while (this.#stale) {
      const { session, store } = this.#options;
      const rows = new Map(await store.load(this.#device));
      const head = rows.get(HEAD) ?? null;
      // A sign-out erased it, perhaps in another tab.
      if (head === null && this.#head !== null) throw new CryptoError("signed_out");
      const index = rows.get(INDEX);
      const backup = rows.get(BACKUP);
      for (const name of [HEAD, INDEX, BACKUP]) rows.delete(name);
      const messenger = session.openMessenger(this.#from, rows, this.#clock());
      this.#open?.free();
      this.#open = messenger;
      if (index !== undefined) this.#index = this.#unseal(INDEX, index);
      if (backup !== undefined) this.#backup = this.#unseal(BACKUP, backup);
      const changes = this.#changes(messenger);
      if (changes.size === 0) {
        this.#head = head;
        this.#stale = false;
      } else if (!(await this.#write(head, changes, {}))) continue;
      call(() => messenger.saved());
    }
  }
}
