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
import { fromHex, toHex } from "./bytes.ts";
import {
  type Clock,
  MARK_SECONDS,
  type Messenger,
  type OpenMessenger,
  type Session,
  systemClock,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { accountStandings, rootKeyPast } from "./directory.ts";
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
import { isInChain, mergeLines, type SavedChat } from "./messageRestore.ts";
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
 * - `asking`: another device started it in the place of a conversation, and
 *   this one does not follow by itself. Lines arrive, nothing can be sent, and
 *   it brings nobody in until the person answered, see `Messages.question`.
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
  | "restored"
  | "asking";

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
  /**
   * The conversation that it takes the place of (protocol section 8.10), which
   * this device need not know, and the account that whoever started it left out
   * because of a broken commit, or `null` for nobody. `Messages.before` says
   * whether the app shows both as one.
   */
  readonly replaces?: Replaces;
  /**
   * Another device of the account went on in it, as the backup says that this
   * one came from.
   */
  readonly restoredAsNext?: true;
  /**
   * When the hub said that others go on without this account in the place of
   * this group. It names neither who started that nor where. Others can still
   * read here.
   */
  readonly leftOut?: number;
}

export interface Replaces {
  readonly id: string;
  readonly without: string | null;
}

/** A conversation as the row `index` holds it. */
type Entry = Conversation & {
  /** The numbers of the lines that the hub has not taken yet. */
  readonly waiting: readonly number[];
  /** The members have to be sent the name of the group, which this account founded. */
  readonly nameDue?: boolean;
  /** The account whose `hidden` line is the last one. */
  readonly hidden?: string;
  /**
   * Whether this account leaves because it met one that it blocks, or had left
   * the conversation that this one replaces. It keeps nothing of the group.
   */
  readonly met?: boolean;
  readonly tried?: Tried;
  /** The other accounts in a group, as the backup that it came from says. */
  readonly others?: readonly string[];
  /** Whether this device goes on in it in the place of the one that it `replaces`. */
  readonly goesOn?: boolean;
  /** Who belongs to the one that it `replaces` and was not in this one at first. */
  readonly absent?: readonly string[];
  /** Whether this account, which left, stays in the other groups of the conversation. */
  readonly only?: boolean;
  /**
   * Whom this device asks about also while they are in the group, as long as
   * `Person.back` asks: people of a way back by mail who added this device, or
   * who were there when another own device did. That one may never have known them.
   */
  readonly inside?: readonly string[];
};

/** What this device knows of the root key of another account. */
interface Person {
  /** The id of the last change that this device took without a question, or `null` for none. */
  readonly agreed: string | null;
  /**
   * A way back by mail to which nobody said yes here. `change` is what a yes
   * agrees to. `asks` is the one place that says whether the person has to
   * answer first. It is set where this device knew the account before the way
   * back, and by `knownBefore`. Only `isThem` ends it, on each device for itself.
   */
  readonly back?: { readonly at: number; readonly change: string | null; readonly asks: boolean };
  /** The way back that a reader has to be told of, and when this device first saw it. */
  readonly mark?: { readonly at: number; readonly seen: number };
}

/** What to say of an account that came back by mail. */
export interface CameBack {
  /** When it was, by the word of whoever came back. */
  readonly at: number;
  /** Whether the person has not said yet that it is them. */
  readonly asks: boolean;
}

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

/** What the person has to know of a conversation that is `asking` (protocol section 8.10). */
export interface Question {
  /** The account whose device added this one, by its signature. */
  readonly by: string | null;
  /** Whether the old conversation still works on this device. */
  readonly works: boolean;
  /** Who belongs to the old one and is not here, beside the one that it leaves out. */
  readonly missing: readonly string[];
  /** Who is here and does not belong to the old one by what this device knows. */
  readonly unknown: readonly string[];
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
  /**
   * The groups that are over here and go on in another one, as long as the hub
   * has not heard of it from this device.
   */
  readonly passed?: readonly string[];
  /** The other accounts that this device asked the directory about for a conversation. */
  readonly people?: Readonly<Record<string, Person>>;
}

/** The words that stand in a field and are not sent, by the names that the app gives them. */
export type Unsent = Readonly<Record<string, { readonly text: string; readonly at: number }>>;

/** The unsent words that a message is made of, which go in the write that has its line. */
export interface SentWords {
  readonly name: string;
  /** Called before `keepUnsent` asks again for what is unsent. */
  readonly onWritten: () => void;
}

/** What to write beside the changes of the messenger. */
interface Rows {
  readonly index?: Index;
  readonly lines?: readonly (readonly [name: string, line: MessageLine])[];
  readonly backup?: BackupState;
  /** A sealed photo that waits, or `null` once it does no more. */
  readonly sealed?: readonly [name: string, bytes: Uint8Array | null];
  readonly words?: SentWords | undefined;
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

/** `not_reachable` gives no reason, as the hub gives none. For `came_back` see `Messages.cameBack`. */
export type StartResult =
  | { readonly ok: true; readonly id: string }
  | { readonly ok: false; readonly error: ApiError | "not_reachable" | "came_back" };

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
 * - `already_replaced`: another device took the place of the conversation with
 *   the same people first, and its welcome comes.
 * - `over`: the conversation is over.
 * - `busy`: other changes kept coming first.
 */
export type GroupRefusal =
  | "not_reachable"
  | "came_back"
  | "account_left"
  | "group_full"
  | "too_many_added"
  | "no_device"
  | "thread_exists"
  | "thread_closed"
  | "already_replaced"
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
/** Those that this device is in. */
const INSIDE: readonly ConversationState[] = ["open", "asking"];
/** Those in which this device cannot go on, but others perhaps can. */
const LOST: readonly ConversationState[] = ["behind", "stuck", "restored"];
/** Those into which this device wants to come back once it cannot go on. */
const RETURNS: readonly ConversationState[] = [...LIVE, "asking", ...LOST];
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
  "already_replaced",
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

/**
 * The index once the person said here that `account` is still the one it was. A
 * way back that asks nothing stays: a backup can still say that the person knew
 * the account.
 */
function agreedTo(index: Index, account: string): Index {
  const { back, ...person } = index.people?.[account] ?? { agreed: null };
  if (!back?.asks) return index;
  return { ...index, people: { ...index.people, [account]: { ...person, agreed: back.change } } };
}

/**
 * `people` once a backup says that the person wrote with `accounts`: it asks
 * also about a way back that this device had met at first contact.
 */
function knownBefore(
  people: Index["people"],
  accounts: Iterable<string>,
): NonNullable<Index["people"]> {
  const known = { ...people };
  for (const account of accounts) {
    const { back, ...person } = known[account] ?? { agreed: null };
    known[account] = { ...person, ...(back && { back: { ...back, asks: true } }) };
  }
  return known;
}

/** Those of `got` that `takes` wants. Whose package is left out is asked for again next time. */
function only({ got, tried }: Packages, takes: (one: Package, place: number) => boolean): Packages {
  const left = got.filter((one, place) => !takes(one, place)).map(({ account }) => account);
  if (left.length === 0) return { got, tried };
  const asked = Object.entries(tried).filter(([account]) => !left.includes(account));
  return { got: got.filter(takes), tried: Object.fromEntries(asked) };
}

/** As many packages as one commit adds. */
const forOneCommit = (all: Packages) => only(all, (_, place) => place < MOST_ADDED);

/**
 * Whether lines can be written in a conversation. A replacement takes none
 * before the hub took it: it can refuse it for another one.
 */
const isWritable = ({ state, replaces }: Entry) =>
  state === "open" || (state === "new" && replaces === undefined);

/**
 * Whether another device began a new conversation in the place of the direct
 * chat, whatever became of that. In a group the others still read in the old one.
 */
const isMoved = (all: readonly Entry[], { id, group }: Entry) =>
  group === null &&
  all.some(({ replaces, state }) => replaces?.id === id && state !== "new" && state !== "refused");

/**
 * @internal What `Messages.before` says of `id` among `all`. No group can name
 * one that began after it, but an index that a stolen device wrote can say so:
 * those that lead back to themselves go on in nothing.
 */
export function chainBefore(
  all: readonly Pick<Entry, "id" | "state" | "goesOn" | "replaces">[],
  id: string,
): readonly string[] {
  const step = (from: string) => {
    const one = all.find((c) => c.id === from);
    if (one?.goesOn !== true || one.state === "refused") return undefined;
    const old = all.find((c) => c.id === one.replaces?.id);
    return old === undefined || LIVE.includes(old.state) ? undefined : old.id;
  };
  const chain = [id];
  let old = step(id);
  while (old !== undefined && !chain.includes(old)) {
    chain.push(old);
    old = step(old);
  }
  const end = old === undefined ? chain.length : chain.indexOf(old) + 1;
  return chain.slice(1, end).reverse();
}

/** Whether this device shows `id` as one with a later one among `all`, also if it only knows that from a backup. */
const isPassed = (all: readonly Entry[], id: string) =>
  all.some(
    ({ goesOn, replaces, state }) =>
      goesOn && replaces?.id === id && ["open", "restored", "ended"].includes(state),
  );

/**
 * @internal The conversation in whose place `id` came, as a backup may say it,
 * or `undefined`. A device that restores it closes the old one for good. So it
 * is only named while this account can go on in `id` or in a later one.
 */
export function savedBefore(all: Parameters<typeof chainBefore>[0], id: string) {
  const goesOn = all.some(
    (c) =>
      (c.state === "open" || LOST.includes(c.state)) &&
      (c.id === id || chainBefore(all, c.id).includes(id)),
  );
  return goesOn ? chainBefore(all, id).at(-1) : undefined;
}

/**
 * @internal The conversation `chat` of a backup, which is not among `all`. The
 * account goes on in it in the place of the one that it names. Where that one
 * works on this device or is `gone`, the person is asked once a member adds the
 * device. Where this account left it, the device leaves this one too.
 */
export function fromBackup(chat: SavedChat, all: readonly Entry[]): Entry {
  const { id, group, replaces } = chat;
  const common = { ...EMPTY, id, state: "restored" } as const;
  const one: Entry =
    group === null
      ? { ...common, with: chat.with ?? "", group }
      : {
          ...common,
          with: null,
          group: {
            founder: group.founder ?? null,
            name: group.name,
            thread: group.thread,
            full: false,
          },
          others: group.others,
        };
  if (replaces === undefined) return one;
  if ([replaces, ...chainBefore([...all, one], replaces)].includes(id)) return one;
  // Its welcome says whom it left out.
  const next = { ...one, replaces: { id: replaces, without: null } };
  const old = all.find((c) => c.id === replaces);
  const isOver = old === undefined || [...LOST, "ended"].includes(old.state);
  // Who was missing at first is out of date.
  return isOver ? { ...next, goesOn: true, absent: [], restoredAsNext: true } : next;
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

const isUnsent = (all: unknown): all is Unsent =>
  typeof all === "object" &&
  !Array.isArray(all) &&
  Object.values(Object(all)).every((one) => {
    const { text, at }: Partial<Record<"text" | "at", unknown>> = Object(one);
    return typeof text === "string" && typeof at === "number";
  });

/** What the row `head` holds after a write. */
const newHead = () => globalThis.crypto.getRandomValues(new Uint8Array(16));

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
  /** The writes of the store, of which each waits for the disk and none for the hub. */
  #writes: Promise<unknown> = Promise.resolve();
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
  readonly #refusals = new Map<string, Refusal>();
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
   * the messenger, which on the web is a script and a module of its own and can fail to arrive.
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
    return state === "new" || INSIDE.includes(state) ? this.#there(id) : [];
  }

  /** The other accounts with a device in a conversation, without those that are still to come. */
  #there(id: string): string[] {
    const lost = call(() => this.#messenger.missing(id));
    return call(() => this.#messenger.accounts(id)).filter((one) => !lost.includes(one));
  }

  /**
   * Who belonged to the conversation that `id` replaces and is not in this one
   * yet. A member's device brings them in once the hub gives a key package of
   * theirs. Whoever left the old one and is not known here to have done so
   * stays among them. None for a thread in which this device goes on: the hub
   * lists its people.
   */
  missing(id: string): readonly string[] {
    const { absent = [], group, replaces, state } = this.#find(id).entry;
    if (group?.thread !== undefined && state !== "asking") return [];
    const there = this.members(id);
    return absent.filter((one) => one !== replaces?.without && !there.includes(one));
  }

  /**
   * The conversations that go on in `id` and are over here, the oldest first.
   * The app shows their lines in front of those of `id`, as one conversation,
   * and does not list them. An answer in `id` can name a message of theirs.
   * None goes on in one that the hub refused.
   */
  before(id: string): readonly string[] {
    return chainBefore(this.#index.conversations, this.#find(id).entry.id);
  }

  /**
   * Whether another device began a new conversation in the place of the direct
   * chat `id`. It takes no message any more, also if it still works here and
   * the new one is over: that device reads nothing there.
   */
  moved(id: string): boolean {
    return isMoved(this.#index.conversations, this.#find(id).entry);
  }

  /**
   * `id` with every conversation that belongs together with it: what it takes
   * the place of, and all that took the place of one of these. To `end` the
   * `whole` of one leaves all of them.
   */
  together(id: string): readonly string[] {
    const all = new Set([id]);
    // One further along the chain with each turn.
    for (let size = 0; size !== all.size; ) {
      size = all.size;
      for (const { id: one, replaces } of this.#index.conversations) {
        if (replaces !== undefined && (all.has(one) || all.has(replaces.id))) {
          all.add(one).add(replaces.id);
        }
      }
    }
    return [...all];
  }

  /**
   * What the app has to say of a conversation that is `asking`, and `null` for
   * any other. Its `group` names the founder, and its `replaces` whom it leaves
   * out. The app does not say as a fact that this account broke the old one:
   * only a device that refused its commit knows. The person answers with `goOn`,
   * or with `end`, where the app asks how far that goes. Nothing presses.
   */
  question(id: string): Question | null {
    const { state, replaces } = this.#find(id).entry;
    const old = this.#index.conversations.find((c) => c.id === replaces?.id);
    if (state !== "asking" || old === undefined) return null;
    const known = this.#others(old.id);
    return {
      by: call(() => this.#messenger.addedBy(id)) ?? null,
      works: LIVE.includes(old.state),
      missing: this.missing(id),
      unknown: this.members(id).filter((one) => !known.includes(one)),
    };
  }

  /**
   * The person goes on in a conversation that is `asking`. If the old one still
   * works here, both go on, and `end` can leave one of them alone.
   */
  goOn(id: string): Promise<void> {
    return this.#alone(async () => {
      await this.#refresh();
      await this.#update(id, (entry) =>
        entry.state === "asking" ? { index: this.#goOn(this.#index, entry) } : {},
      );
      this.#due.add(id);
    });
  }

  /**
   * That `account` came back by mail (directory protocol section 8.8), for 90
   * days, and until `isThem` if this device knew it before: the app asks the
   * person then. At first contact there is nothing to compare, so it `asks`
   * nothing. `null` for any other account.
   */
  cameBack(account: string): CameBack | null {
    const { back, mark } = this.#index.people?.[account] ?? {};
    if (back?.asks) return { at: back.at, asks: true };
    // The directory is asked only about those in a conversation that goes on.
    const isOver = !mark || this.#clock() >= Math.max(mark.at, mark.seen) + MARK_SECONDS;
    return isOver ? null : { at: mark.at, asks: false };
  }

  /**
   * About whom the conversation `id` asks, of the accounts for which `cameBack`
   * does: whose new device waits for a yes, and who is `isInside`. For the first
   * the yes of any member of a group is enough. After that the account is in
   * there, and the group asks no more.
   */
  asksAbout(id: string): readonly string[] {
    const { entry } = this.#find(id);
    if (!LIVE.includes(entry.state)) return [];
    const reads = this.#unsure(entry);
    if (entry.with !== null) return reads;
    const waits = [...call(() => this.#messenger.missing(id)), ...this.missing(id)];
    return [...new Set([...waits.filter((one) => this.#asks(one)), ...reads])];
  }

  /** Whether `account`, about whom the group `id` asks, reads there already what the others write. */
  isInside(id: string, account: string): boolean {
    const { entry } = this.#find(id);
    return entry.with === null && this.#unsure(entry).includes(account);
  }

  /** Whether the person has to say first that `account` is still the one it was, see `Person.back`. */
  #asks(account: string): boolean {
    return this.#index.people?.[account]?.back?.asks === true;
  }

  /**
   * Who would read what this device writes in a conversation and is asked about:
   * the other one of a direct chat, or those `inside` a group. Whoever is out of
   * it reads nothing, and counts again once a member brings them back.
   */
  #unsure({ id, with: other, inside = [] }: Entry): readonly string[] {
    const asked = (other !== null ? [other] : inside).filter((one) => this.#asks(one));
    if (other !== null || asked.length === 0) return asked;
    const there = this.#there(id);
    return asked.filter((one) => there.includes(one));
  }

  /** Whether one of `#unsure` has a device among those that are `there`, also by the directory's last answer. */
  #isWithUnsure(entry: Entry, there: readonly string[]): boolean {
    const active = this.#unsure(entry).flatMap(
      (one) => call(() => this.#messenger.listed(one)) ?? [],
    );
    return active.some((device) => there.includes(device));
  }

  /**
   * The person says that `account` is still the one it was. With the next
   * `sync` its devices come into every conversation in which it belongs.
   */
  isThem(account: string): Promise<void> {
    return this.#alone(async () => {
      await this.#refresh();
      await this.#store(() => ({ index: agreedTo(this.#index, account) }));
      // Also a thread to which the account belongs by the hub's list alone.
      for (const { id } of this.#index.conversations) this.#due.add(id);
    });
  }

  /**
   * Starts a direct chat with `account` (hex), or gives the newest that is not
   * over, also one that is `asking`. One that is `moved` counts as over.
   */
  async start(account: string): Promise<StartResult> {
    const started = await this.#answer(async () => {
      const all = this.#index.conversations;
      const goesOn = (c: Entry) => [...LIVE, "asking"].includes(c.state) && !isMoved(all, c);
      const open = all.findLast((c) => c.with === account && goesOn(c));
      return this.#started(open?.id ?? (await this.#create([account], null)));
    });
    if (started.ok) return started;
    const { error } = started;
    // Nothing else of a `GroupRefusal` happens to two accounts.
    const why = error === "came_back" ? error : "not_reachable";
    return { ok: false, error: typeof error === "string" ? why : error };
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
      return this.#sent(await this.#create(others, group));
    });
  }

  /**
   * Starts a conversation that takes the place of `id`, which is over on this
   * device, with everybody who belongs to it (protocol section 8.10). Only a
   * person starts one: other devices can perhaps still go on in the old one and
   * add this one again. It leaves out the account whose commit this device
   * refused, if that is known and `id` is neither a direct chat nor a thread.
   * Whom nobody reaches yet comes later, see `missing`.
   *
   * Gives the id of the one to go on in. That is `id` if a member added this
   * device again meanwhile, and one of another device if its welcome is there,
   * which can be `asking`. One that did not reach the hub is `new` and goes
   * with the next `sync`. It takes no messages before the hub took it, and has
   * no lines if the hub refuses it.
   */
  replace(id: string): Promise<GroupResult> {
    return this.#answer(async () => {
      // A welcome can wait in the queue.
      await this.#deliver();
      const { entry } = this.#find(id);
      const next = this.#index.conversations.find(
        ({ replaces, state }) => replaces?.id === id && (state === "new" || INSIDE.includes(state)),
      );
      if (next !== undefined) return this.#sent(next.id);
      if (entry.state === "open") return { ok: true, id, waiting: false };
      if (!LOST.includes(entry.state)) throw new Refusal("over");
      const { with: other, group: before } = entry;
      const isThread = before?.thread !== undefined;
      // The messenger does not know one that comes from a backup.
      const names = before !== null && !isThread && entry.state !== "restored";
      const without = names ? (call(() => this.#messenger.blamed(id)) ?? null) : null;
      const group = before && {
        ...before,
        founder: before.founder === without ? null : before.founder,
        full: false,
      };
      this.#messenger.forget(false);
      const all = isThread
        ? await this.#belong(entry)
        : other === null
          ? this.#others(id)
          : [other];
      let people = all.filter((one) => one !== without);
      const listed = await this.#listed([...people, this.#own]);
      const packages = forOneCommit(await this.#packages(listed, {}));
      const has = (one: string) => packages.got.some(({ account }) => account === one);
      if (!people.some(has)) throw this.#unreached(people);
      for (;;) {
        const used = [this.#own, ...people];
        const got = only(packages, ({ account }) => used.includes(account));
        const made = await this.#create(people, group, got, { id, without });
        this.#due.add(made);
        try {
          return await this.#sent(made);
        } catch (error) {
          // Somebody left or was taken out while this device was away. The hub
          // names all of them, so the next try goes without them.
          const away = error instanceof Refusal ? error.accounts : [];
          const stay = people.filter((one) => !away.includes(one));
          if (stay.length === people.length || !stay.some(has)) throw error;
          people = stay;
        }
      }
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
      // The newest is the one that the others go on in.
      const groups = conversations.filter(({ group }) => group?.thread === request);
      const there =
        groups.filter(({ state }) => LIVE.includes(state)).at(-1) ??
        groups.find(({ state }) => state === "asking");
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
      if (reached.length === 0) throw this.#unreached(others);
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
        // The hub hands out few packages of a device: another round takes the same, and
        // none is asked for who came in with the look before.
        got ??= (await this.#reachable(missing())).got;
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
      // Also one that would come in later.
      () => !this.#others(id).includes(account),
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
        takes = group?.founder === this.#own && isWritable(entry);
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
   * `CryptoError` for a text that cannot be sent, such as `too_long`. The
   * unsent `words` go with it, so no end of the app leaves both or neither.
   */
  send(
    id: string,
    text: string,
    replyTo: MessageRef | StoryRef | null = null,
    words?: SentWords,
  ): Promise<number | null> {
    return this.#alone(async () => {
      await this.#refresh();
      call(() => this.#messenger.check(text));
      return this.#say(id, { text, replyTo }, { words });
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
    words?: SentWords,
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
      const row = [this.#photoName(photo), sealed] as const;
      return this.#say(id, { text: caption, replyTo: null, photo }, { words, sealed: row });
    });
  }

  async #say(
    id: string,
    said: Pick<MessageOf, "text" | "replyTo" | "photo">,
    beside: Pick<Rows, "sealed" | "words">,
  ): Promise<number | null> {
    const message = newMessage();
    const [kind, account, at] = ["message", this.#own, this.#clock()] as const;
    const line = { kind, id: message, account, at, ...said, state: "waiting" } as const;
    let number: number | null = null;
    await this.#update(id, (entry) => {
      const takes = isWritable(entry) && !isMoved(this.#index.conversations, entry);
      number = takes ? entry.lines + 1 : null;
      if (number === null) return {};
      const waiting = [...entry.waiting, number];
      return { ...this.#append({ ...entry, waiting }, line), ...beside };
    });
    return number;
  }

  /** What `keepUnsent` last wrote, here or in another tab. */
  async unsent(): Promise<Unsent> {
    const [row = null] = await this.#options.store.read(this.#device, [this.#unsentName]);
    return this.#openUnsent(row) ?? {};
  }

  /**
   * What the row of the unsent words holds, or `null` if it does not open.
   * Nobody can bring those words back, and they must not keep a message from
   * going, so the next write of the row takes its place.
   */
  #openUnsent(row: Uint8Array | null): Unsent | null {
    if (row === null) return {};
    try {
      const all: unknown = this.#unseal(this.#unsentName, row);
      return isUnsent(all) ? all : null;
    } catch {
      return null;
    }
  }

  /**
   * Keeps the texts that `words` gives, each in the place of the one before,
   * and drops those that are empty. Unlike the other calls it waits for no
   * `sync`: a phone can end the app while that waits for the hub. So `words` is
   * asked only when the write is due, and again if another tab came first. It
   * gets what is `kept` until then, also by other tabs. No backup has them.
   */
  keepUnsent(words: (kept: Unsent) => ReadonlyMap<string, string>): Promise<void> {
    const { store } = this.#options;
    return this.#inTurn(async () => {
      for (;;) {
        const name = this.#unsentName;
        const [expected = null, row = null] = await store.read(this.#device, [HEAD, name]);
        if (expected === null) throw new CryptoError("signed_out");
        const before = this.#openUnsent(row);
        const kept = { ...before };
        let isNew = before === null;
        for (const [one, text] of words({ ...before })) {
          if ((kept[one]?.text ?? "") === text) continue;
          isNew = true;
          if (text === "") delete kept[one];
          else kept[one] = { text, at: this.#clock() };
        }
        if (!isNew) return;
        const head = newHead();
        const changes = new Map([[name, this.#sealUnsent(kept)], [HEAD, head] as const]);
        if (!(await store.write(this.#device, expected, changes))) continue;
        // Nothing else changed, so this object needs to read nothing again.
        if (sameHead(this.#head, expected)) this.#head = head;
        return;
      }
    });
  }

  #sealUnsent(all: Unsent): Uint8Array | null {
    if (Object.keys(all).length === 0) return null;
    return call(() => this.#messenger.seal(this.#unsentName, JSON.stringify(all)));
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
    for (const [place, entry] of this.#index.conversations.entries()) {
      const { id, state, waiting } = entry;
      const over = !LIVE.includes(state);
      if (!over && (state !== "open" || this.#unsure(entry).length > 0)) continue;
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

  /**
   * Leaves an open conversation, or one that is `asking`, with every device of
   * the account. The next `sync` tells the hub. A direct chat ends for both.
   *
   * It leaves the `whole` conversation: also the one that it replaces and any
   * that replaces it, so nobody brings the account back. With `group` it leaves
   * this group alone, for a person who only declines a replacement, or keeps the
   * other one of two that both go on (protocol section 8.10). One that the app
   * shows together with those `before` it is always left as a whole.
   */
  end(id: string, scope: "whole" | "group" = "whole"): Promise<void> {
    return this.#alone(async () => {
      await this.#refresh();
      if (!INSIDE.includes(this.#find(id).entry.state)) return;
      const only = scope === "group" && this.before(id).length === 0;
      const left = () => ({ index: this.#left(id, only) });
      const done = await this.#operate((messenger, now) => messenger.leave(id, now), left);
      if (done === null) await this.#store(left);
      // The messenger does not know yet that the account leaves the others too.
      for (const c of this.#index.conversations) if (c.state === "left") this.#due.add(c.id);
    });
  }

  /** The index once this account left the group `id`, and unless `only` that one, all of its conversation. */
  #left(id: string, only: boolean): Index {
    const all = new Set(only ? [id] : this.together(id));
    const conversations = this.#index.conversations.map((c): Entry => {
      if (!all.has(c.id)) return c;
      if (INSIDE.includes(c.state)) return { ...c, state: "left", only };
      return LOST.includes(c.state) ? { ...c, state: "ended" } : c;
    });
    const waits = Object.entries(this.#index.lost ?? {}).filter(([one]) => !all.has(one));
    return { ...this.#index, conversations, lost: Object.fromEntries(waits) };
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

  /** The conversations with a message, and those that are shown as one with another. */
  #backedUp(): BackupChat[] {
    const all = this.#index.conversations;
    const chats = all.map(({ state, waiting, lines, ...entry }) => {
      const upto = LIVE.includes(state) ? Math.min(lines, ...waiting.map((n) => n - 1)) : lines;
      return { ...entry, upto, replaces: savedBefore(all, entry.id) };
    });
    return chats.filter((chat) => chat.at !== null || isInChain(chats, chat));
  }

  /** The other accounts in a group, also in one that is over, as far as this device still knows them. */
  #others(id: string): string[] {
    try {
      return this.#messenger.accounts(id);
    } catch {
      return [...(this.#find(id).entry.others ?? [])];
    }
  }

  /** The other accounts in a conversation of a backup, and those who wrote there. */
  #namedBy({ with: other, group }: SavedChat, saved: readonly MessageLine[][]): Set<string> {
    const wrote = saved.flat().flatMap((one) => (one.kind === "message" ? [one.account] : []));
    const all = new Set([...(other === null ? [] : [other]), ...(group?.others ?? []), ...wrote]);
    all.delete(this.#own);
    return all;
  }

  /** Puts the lines of backups among those that the conversation has, in one write. */
  async #merge(chat: SavedChat, saved: readonly MessageLine[][]): Promise<void> {
    const { id } = chat;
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
      const people = knownBefore(this.#index.people, this.#namedBy(chat, saved));
      if (there !== undefined && lines.length === own.length) {
        if (await this.#write(this.#head, new Map(), { index: { ...this.#index, people } })) return;
        continue;
      }
      // Another line can be the last one now.
      const { hidden: _, ...before } = there ?? fromBackup(chat, conversations);
      const at = lines.filter(({ kind }) => kind === "message").at(-1)?.at ?? null;
      const waiting = before.waiting.flatMap((number) => {
        const line = own[number - 1];
        return line === undefined ? [] : [lines.indexOf(line) + 1];
      });
      const index = this.#with({ ...before, lines: lines.length, waiting, at });
      // The person went on elsewhere, so the old one is over also if a member adds this device there.
      const all = index.conversations;
      const over = (c: Entry) => LOST.includes(c.state) && isPassed(all, c.id);
      const rows = {
        index: {
          ...index,
          people,
          conversations: all.map((c): Entry => (over(c) ? { ...c, state: "ended" } : c)),
          numbering: (index.numbering ?? 0) + 1,
        },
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

  /**
   * Makes a conversation with `accounts`, and gives its id. The hub does not
   * know it yet. Only one that `replaces` another can lack packages of some.
   */
  async #create(
    accounts: readonly string[],
    group: Group | null,
    packages?: Packages,
    replaces?: Replaces,
  ): Promise<string> {
    if (packages === undefined) this.#messenger.forget(false);
    const { got, tried } = packages ?? (await this.#reachable([...accounts, this.#own]));
    const [account = ""] = accounts;
    const made = await this.#operate<string>(
      (messenger, now) => {
        const [all, isGroup, data] = [[...accounts], group !== null, got.map((one) => one.data)];
        return replaces === undefined
          ? messenger.create(all, isGroup, data, now)
          : messenger.replace(replaces.id, replaces.without, all, isGroup, data, now);
      },
      (id) => {
        const who = group === null ? { with: account, group } : { with: null, group };
        const nameDue = group?.founder === this.#own && group.name !== null;
        const there = (one: string) => got.some((each) => each.account === one);
        const absent = accounts.filter((one) => !there(one));
        const place = replaces && { replaces, goesOn: true, absent };
        const entry = { ...EMPTY, ...who, id, state: "new", nameDue, tried, ...place } as const;
        return { index: this.#with(entry) };
      },
    );
    if (made === null) throw new Refusal("not_reachable");
    return made.outcome;
  }

  /** The conversation `id`, which is written down whatever the hub does not answer. */
  async #sent(id: string): Promise<GroupResult> {
    await this.#started(id).catch((error: unknown) => {
      if (!(error instanceof Halt)) throw error;
    });
    return { ok: true, id, waiting: this.#find(id).entry.state === "new" };
  }

  /** Whether the hub took the conversation `id`. */
  async #started(id: string): Promise<GroupResult> {
    const error = await this.#deliver();
    const { state } = this.#find(id).entry;
    if (state === "refused") throw this.#refusals.get(id) ?? new Refusal("not_reachable");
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
        if (refusal !== undefined) throw refusal;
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
    if (without.length > 0) throw this.#unreached(without);
    return all;
  }

  /** Why none of `accounts` comes in: those about whom the person has to answer first, if any. */
  #unreached(accounts: readonly string[]): Refusal {
    const back = accounts.filter((account) => this.#asks(account));
    return back.length > 0
      ? new Refusal("came_back", back)
      : new Refusal("not_reachable", accounts);
  }

  #alone<T>(run: () => Promise<T>): Promise<T> {
    const done = this.#last.then(run);
    this.#last = done.catch(() => {});
    return done;
  }

  /** Runs one write of the store after the other. */
  #inTurn<T>(run: () => Promise<T>): Promise<T> {
    const done = this.#writes.then(run);
    this.#writes = done.catch(() => {});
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
    await this.#tell();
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
    const live = there !== undefined && !LOST.includes(there.state);
    if (!live && this.#index.lost?.[id] !== undefined) return this.#index;
    const index = live ? this.#with({ ...there, state }) : this.#index;
    const next = this.#next(id);
    if (next !== undefined) return this.#goOn(index, next);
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

  /** The conversation in which this device goes on in the place of `id`. */
  #next(id: string): Entry | undefined {
    return this.#index.conversations.find(
      ({ goesOn, replaces, state }) => goesOn && replaces?.id === id && state === "open",
    );
  }

  /**
   * The index once this device goes on in `entry`. If the one that it replaces
   * is over here, the device asks no more to be added there, and the hub has to
   * hear of it.
   */
  #goOn(index: Index, entry: Entry): Index {
    const { goesOn, group, replaces } = entry;
    // Whoever joined does not have the name from its founder.
    const names = !goesOn && group?.founder === this.#own && group.name !== null;
    const now = { ...entry, state: "open", goesOn: true, ...(names && { nameDue: true }) } as const;
    const next = this.#with(now, index);
    if (replaces === undefined) return next;
    const old = index.conversations.find((c) => c.id === replaces.id);
    const { [replaces.id]: waits, ...lost } = index.lost ?? {};
    // Also one that this device never got into and waits for.
    const over = old === undefined ? waits !== undefined : [...LOST, "ended"].includes(old.state);
    if (!over) return next;
    const passed = (index.passed ?? []).filter((one) => one !== replaces.id);
    return {
      ...next,
      conversations: next.conversations.map((c) => (c === old ? { ...c, state: "ended" } : c)),
      lost,
      passed: [...passed, replaces.id],
    };
  }

  /**
   * Whether this device goes on without a question in the group `now`, which
   * takes the place of `old`: what it says fits what the device knew of `old`
   * (protocol section 8.10). `people` are those of a thread by the hub's list.
   */
  #follows(now: Entry, old: Entry, without: string | null, people: readonly string[]): boolean {
    const isThread = old.group?.thread !== undefined;
    const known = isThread ? people : this.#others(old.id);
    const other = this.#index.conversations.some(
      ({ id, goesOn, replaces, state }) =>
        id !== now.id &&
        goesOn &&
        replaces?.id === old.id &&
        state !== "refused" &&
        // The hub refuses the second one that leaves out the same.
        !(state === "new" && replaces.without === without),
    );
    // The messenger does not know one that comes from a backup.
    const blamed =
      old.state === "restored" ? undefined : call(() => this.#messenger.blamed(old.id));
    const founder = old.group?.founder ?? null;
    return (
      LOST.includes(old.state) &&
      !other &&
      (old.group === null) === (now.group === null) &&
      old.group?.thread === now.group?.thread &&
      this.#there(now.id).every((one) => known.includes(one)) &&
      (without === null || without === blamed) &&
      (now.group?.founder ?? null) === (founder === without ? null : founder)
    );
  }

  /** Tells the hub of the groups that go on in another one here, so that they can end there. */
  async #tell(): Promise<void> {
    for (const id of this.#index.passed ?? []) {
      const path = { group: id };
      const answer = await this.#options.client.post("/messaging/groups/{group}/followed", {
        path,
      });
      const refused = problem(answer);
      // This device is in the new one no more, or not yet by what the hub knows.
      if (refused !== null && !refused.is("not_a_member")) {
        this.#note(new Halt(refused));
        return;
      }
      await this.#store(() => {
        const passed = (this.#index.passed ?? []).filter((one) => one !== id);
        return { index: { ...this.#index, passed } };
      });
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
    const replaced = this.#index.conversations.find((c) => c.id === entry.replaces?.group_id);
    // Without the list of a thread the device asks the person.
    const people = replaced
      ? await this.#belong(replaced).catch((error: unknown) => this.#note(error) || [])
      : [];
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
          // Of a group that it was in, the device does not take the hub's word for whose thread it
          // is. A backup says less than the hub: a false one could bring in the people of a request.
          const heard = there === undefined || there.state === "restored";
          // The hub says of a founder who was deleted that there is none, and a backup can be older.
          const last = heard && entry.group ? null : (there?.group?.founder ?? null);
          const founder = entry.group?.founder ?? last;
          const named = heard && entry.group ? entry.group : there?.group;
          const thread = named?.thread ?? undefined;
          const replaces = this.#replaces(id);
          const old = this.#index.conversations.find((c) => c.id === replaces?.id);
          // The one that it knew, until the founder gives it again.
          const name = old?.group?.name ?? null;
          const who =
            outcome.with === null
              ? { with: null, group: { founder, name, thread, full: false } }
              : { with: outcome.with, group: null };
          // Somebody brought it to a person it blocks (protocol section 7.2). For
          // the hub nobody of the old group is new in the one that replaces it.
          const meets = entry.group?.invited === true && this.#meets(id, blocked);
          // Whoever left the old one leaves the new one too.
          const met = meets || (old?.state === "left" && there?.goesOn !== true);
          // Of one that was over: who is in there now is not who was when the person wrote.
          const waiting = there !== undefined && LIVE.includes(there.state) ? there.waiting : [];
          const as = there?.group && { ...there, group: { ...there.group, founder, thread } };
          const before = as ?? there ?? { ...EMPTY, ...who, id };
          const by = call(() => this.#messenger.addedBy(id));
          const brings = by === this.#own ? this.#there(id) : by == null ? [] : [by];
          // Whoever adds this device again says nothing about whom it asked about there.
          const inside = [...(there?.inside ?? []), ...(old?.inside ?? []), ...brings];
          const { [id]: _, ...lost } = this.#index.lost ?? {};
          const now: Entry = {
            ...before,
            state: met ? "left" : "open",
            met,
            waiting,
            inside: [...new Set(inside)].filter((one) => this.#index.people?.[one]?.back),
            ...(replaces && {
              replaces,
              absent: there?.absent ?? this.#absent(id, old, people),
            }),
          };
          const index = { ...this.#with(now), lost };
          // A member added it again where it goes on in another one. The hub hears that again.
          if (there?.state === "ended" && isPassed(this.#index.conversations, id)) {
            const next = this.#next(id);
            const over = this.#with({ ...now, state: "ended" }, index);
            return { index: next === undefined ? over : this.#goOn(over, next) };
          }
          if (met || replaces === null) return { index };
          const follows =
            there?.goesOn === true ||
            old === undefined ||
            this.#follows(now, old, replaces.without, people);
          return {
            index: follows
              ? this.#goOn(index, now)
              : this.#with({ ...now, state: "asking" }, index),
          };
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
            if (!INSIDE.includes(there.state)) return {};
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
            const moved = [...came, ...went];
            const now = {
              ...there,
              tried: Object.fromEntries(tried),
              ...(there.absent && { absent: there.absent.filter((one) => !moved.includes(one)) }),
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
            if (!gone || there.group !== null || !INSIDE.includes(there.state)) return {};
            return { index: this.#with({ ...there, state: "gone" }) };
          }
          case "left_out":
            return { index: this.#with({ ...there, leftOut: at }) };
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
    const { state, group, replaces, only } = this.#find(id).entry;
    // A thread waits for whoever comes next: the hub knows no other group for it.
    const ends = group !== null && group.thread === undefined;
    if (state === "open" && ends && this.#others(id).length === 0) {
      this.#due.add(id);
      await this.#move(id, "gone");
      return true;
    }
    const over = state === "left" || state === "gone";
    if (!over && !LIVE.includes(state)) return false;
    // A member added this device to the old one again, so it goes on there. Mostly the hub never
    // heard of this one. If it took it and only the answer was lost, that member's commit was
    // already on its way: the others can then go on in this one, and add this device to it.
    const old = this.#index.conversations.find((c) => c.id === replaces?.id);
    if (state === "new" && old?.state === "open") {
      await this.#operate((messenger, now) => messenger.answered(id, "already_replaced", now));
    }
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
            // The hub takes the thread of a replacement from the old group.
            body: { ...request.create, thread: replaces ? null : (group?.thread ?? null) },
          })
        : "commit" in request
          ? await client.post("/messaging/groups/{group}/commits", { path, body: request.commit })
          : await client.post("/messaging/groups/{group}/leave", {
              path,
              body: { ...request.leave, ...(only && { only_this_group: true }) },
            });
    const refused = problem(answer);
    const code = refused === null ? undefined : (codeOf(refused) ?? "unknown");
    // A creation that is refused is no longer there to ask.
    const brings = replaces !== undefined && "commit" in request;
    const lost = brings ? call(() => this.#messenger.missing(id)) : [];
    await this.#operate((messenger, now) => messenger.answered(id, code, now));
    if (code === "account_left") await this.#forgo(id, lost);
    const queued = code === undefined || code === "epoch_conflict" || code === "fell_behind";
    if (refused === null || queued) return true;
    if (this.#request(id) !== null) throw new Halt(refused);
    const reason = REFUSALS.find((one) => refused.is(one)) ?? refused;
    this.#refusals.set(id, new Refusal(reason, refused.read().accounts ?? []));
    return true;
  }

  /** Counts those of `lost` no more as missing whom the messenger gave up since then. */
  async #forgo(id: string, lost: readonly string[]): Promise<void> {
    if (lost.length === 0) return;
    const now = call(() => this.#messenger.missing(id));
    const stays = (one: string) => !lost.includes(one) || now.includes(one);
    await this.#update(id, (entry) => ({
      index: this.#with({ ...entry, absent: entry.absent?.filter(stays) ?? [] }),
    }));
  }

  /** What a conversation takes the place of, as whoever started it meant it. */
  #replaces(id: string): Replaces | null {
    const replaces: { group_id: string; without: string | null } | null = JSON.parse(
      call(() => this.#messenger.replaces(id)),
    );
    return replaces && { id: replaces.group_id, without: replaces.without };
  }

  /** Who belongs to `old`, or in a thread to the hub's list, and has no device in the group `id`. */
  #absent(id: string, old: Entry | undefined, people: readonly string[]): readonly string[] {
    if (old === undefined) return [];
    const there = this.#there(id);
    const all = old.group?.thread === undefined ? this.#others(old.id) : people;
    return all.filter((one) => !there.includes(one));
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
   * the others still go. Who is missing in a replacement comes one account with
   * each commit: the hub refuses all of a commit for one who left the old group.
   */
  async #compare(id: string): Promise<void> {
    const { entry } = this.#find(id);
    const there = call(() => this.#messenger.devices(id));
    const lost = call(() => this.#messenger.missing(id));
    const members = this.#others(id).filter((one) => !lost.includes(one));
    const listed = await this.#listed([...members, this.#own]);
    const isThread = entry.group?.thread !== undefined;
    try {
      const guests = isThread ? await this.#belong(entry) : lost;
      listed.push(...(await this.#listed(guests.filter((one) => !members.includes(one)))));
    } catch (error) {
      this.#note(error);
    }
    // One that waits has a place, which the commit that adds it takes away.
    const waits = this.#waits.get(id);
    // Who comes now can know of no question, and would write to whoever this device asks about.
    const missing = this.#isWithUnsure(entry, there)
      ? []
      : listed.filter(({ device }) => !there.includes(device) || waits?.has(device));
    let before = entry.tried ?? {};
    for (const { account, device } of missing) {
      if ((waits?.get(device) ?? Number.POSITIVE_INFINITY) === Number.POSITIVE_INFINITY) continue;
      waits?.set(device, Number.POSITIVE_INFINITY);
      const { [account]: _, ...others } = before;
      before = others;
    }
    let packages: readonly Package[] = [];
    const alone = isThread ? [] : lost;
    try {
      const { got, tried } = forOneCommit(await this.#packages(missing, before, alone));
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
    // The next one who is missing comes with another commit.
    else if (packages.some((one) => alone.includes(one.account))) this.#due.add(id);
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
    // Whoever came back by mail and wrote first is in there already.
    if (this.#unsure(entry).length > 0) return false;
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
      if (this.#others(id).length === 0) return false;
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

  /**
   * The other devices of `accounts` that the directory lists as active, and
   * that may come into a conversation from here.
   */
  async #listed(accounts: readonly string[]): Promise<MessageDevice[]> {
    const all: MessageDevice[] = [];
    for (const account of accounts) {
      const listed = () => call(() => this.#messenger.listed(account));
      if (listed() === undefined) await this.#ask(account);
      if (this.#asks(account)) continue;
      for (const device of listed() ?? []) all.push({ account, device });
    }
    return all.filter(({ device }) => device !== this.#device);
  }

  /**
   * Key packages of `missing`, as far as the hub hands them out, from each
   * account that `before` does not say to wait for, and what that is now. Those
   * of the accounts in `alone` of one account at most.
   */
  async #packages(
    missing: readonly MessageDevice[],
    before: Tried,
    alone: readonly string[] = [],
  ): Promise<Packages> {
    const all: Package[] = [];
    let tried = before;
    for (const account of new Set(missing.map((device) => device.account))) {
      const isAlone = alone.includes(account);
      if (isAlone && all.some((one) => alone.includes(one.account))) continue;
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
    const standings = await this.#standings(account);
    if (account !== this.#own) await this.#meet(account);
    // A write can open the messenger anew, which knows nothing of an answer then. It learns all
    // devices: a commit by which another member brought a new one in has to hold here too.
    this.#messenger.learn(account, standings);
  }

  /**
   * Compares the root key of `account` with the one that this device knew. One
   * that it did not know is no news, but for an account that is in a
   * conversation already, such as one of before this device kept root keys.
   */
  async #meet(account: string): Promise<void> {
    const { crypto, viewer } = this.#options;
    const markAt = viewer.cameBackAt(fromHex(account));
    // By what is stored then: the person can say yes in another tab meanwhile.
    await this.#store(() => {
      const { conversations, people, ...index } = this.#index;
      const known = people?.[account];
      const agreed = known?.agreed ?? null;
      const { cameBackAt: at, last } = rootKeyPast(crypto, viewer, account, agreed);
      const isKnown = known !== undefined || this.#isIn(account);
      // An answer without the way back can be an older one, so the question stays.
      const back = at === null ? known?.back : { at, change: last, asks: isKnown };
      const { mark } = known ?? {};
      const now: Person = {
        agreed: back?.asks ? agreed : last,
        ...(back && { back }),
        ...(markAt !== null && {
          mark: mark?.at === markAt ? mark : { at: markAt, seen: this.#clock() },
        }),
      };
      if (JSON.stringify(now) === JSON.stringify(known)) return {};
      // Another array, by which a page sees that there is something new.
      const met = { conversations: [...conversations], people: { ...people, [account]: now } };
      return { index: { ...index, ...met } };
    });
  }

  /** Whether `account` is in one of the conversations. */
  #isIn(account: string): boolean {
    return this.#index.conversations.some(
      (one) => one.with === account || this.#others(one.id).includes(account),
    );
  }

  #standings(account: string): Promise<string> {
    const { client, viewer } = this.#options;
    return accountStandings(client, viewer, account, "asked");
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

  /** The same, so the store does not say that somebody began to write. */
  get #unsentName(): string {
    return MESSAGE + this.#messenger.hide("unsent");
  }

  /** The index with `entry` in the place of its conversation, or as the last one. */
  #with(entry: Entry, index = this.#index): Index {
    const all = [...index.conversations];
    const same = all.findIndex((c) => c.id === entry.id);
    // One that the hub refused has no lines, so the next try can have its place.
    const refused = ({ state, replaces }: Entry) =>
      state === "refused" && replaces !== undefined && replaces.id === entry.replaces?.id;
    const place = same === -1 ? all.findIndex(refused) : same;
    all[place === -1 ? all.length : place] = entry;
    return { ...index, conversations: all };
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
  #write(
    expected: Uint8Array | null,
    changes: Map<string, Uint8Array | null>,
    { index, lines = [], backup, sealed, words }: Rows,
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
    if (changes.size === 0) return Promise.resolve(true);
    const head = newHead();
    changes.set(HEAD, head);
    // Until the store said that it wrote, nobody knows what it holds.
    this.#stale = true;
    return this.#inTurn(async () => {
      if (words !== undefined) {
        const { [words.name]: _, ...others } = await this.unsent();
        changes.set(this.#unsentName, this.#sealUnsent(others));
      }
      if (!(await this.#options.store.write(this.#device, expected, changes))) return false;
      this.#stale = false;
      this.#head = head;
      if (index !== undefined) this.#index = index;
      if (backup !== undefined) this.#backup = backup;
      words?.onWritten();
      return true;
    });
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
