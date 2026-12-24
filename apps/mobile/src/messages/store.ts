// The conversations of the signed-in account on this device, for the pages
// that show them. `Messages` of the client core owns what they hold; this
// loads it with the first page, asks the hub for new messages while a page is
// open, and joins the conversations with one person to one page.

import type { Conversation, MessageLine, StoryRef } from "@whitespace/crypto";
import { graphemes } from "@whitespace/ui";
import type { AccountApi, NewReport } from "../session/controller";
import { isCommentTextCode, type Problem, problemOf, problemOfThrown } from "../session/problems";
import type { Byline } from "../state/accountStores";
import { type DraftClock, platformClock } from "../state/draft";

/** How long until the next look for messages: while something is written or comes, and otherwise. */
const QUICK_MS = 5_000;
const SLOW_MS = 30_000;
/** How many looks stay quick after the last message: two minutes. */
const QUICK_LOOKS = 24;

export type MessagesSnapshot = {
  /** `failed`: the messenger did not load, or the device's store did not open. */
  readonly phase: "loading" | "failed" | "ready";
  /** Oldest first. A change gives another array. */
  readonly conversations: readonly Conversation[];
  readonly people: ReadonlyMap<string, Byline>;
  /** Why the last look for messages did not end well. */
  readonly problem: Problem | null;
};

/** A person the account has messages with. */
export type Chat = {
  readonly account: string;
  /** When the last message came or was written. */
  readonly at: number;
  readonly unread: boolean;
};

export type OverState = Exclude<Conversation["state"], "new" | "open">;

type ReportedMessages = NonNullable<NewReport["messages"]>;

/** Where a line stands. */
type Place = { readonly conversation: string; readonly number: number };

/** A line, or where a conversation ended, after its last line. */
export type ThreadLine = { readonly key: string } & (
  | (MessageLine & Place)
  | { readonly kind: "over"; readonly state: OverState }
);

/** What became of an answer to a story, or why it is not written down. */
export type StoryAnswer =
  | { readonly written: Extract<MessageLine, { kind: "message" }>["state"] }
  | { readonly failed: Problem | "not_reachable" };

/** What the account and one person wrote to each other, oldest first. */
export type Thread = {
  readonly lines: readonly ThreadLine[];
  /** Whether there are older lines. */
  readonly earlier: boolean;
  /** The conversation that takes a message, or `null` without one. */
  readonly open: string | null;
};

/** The most of a text that shows (messaging protocol, sections 9.2 and 13.2). */
const TEXT_CLUSTERS = 2_000;
const TEXT_BYTES = 10_000;

/**
 * As much of `text` as a composer lets through. A changed client can send
 * 65,535 line breaks.
 */
export function shownText(text: string): string {
  // A cluster has a character or more, and a character three bytes at most.
  if (text.length <= TEXT_CLUSTERS) return text;
  const encoder = new TextEncoder();
  let bytes = 0;
  const all = graphemes(text);
  const over = all.findIndex((cluster, at) => {
    bytes += encoder.encode(cluster).length;
    return at >= TEXT_CLUSTERS || bytes > TEXT_BYTES;
  });
  return over === -1 ? text : `${all.slice(0, over).join("")}…`;
}

/** The people the account has messages with, the newest message first. */
export function chatsOf(conversations: readonly Conversation[]): Chat[] {
  const chats = new Map<string, Chat>();
  for (const { with: account, at, unread } of conversations) {
    if (at === null) continue;
    const known = chats.get(account);
    chats.set(account, {
      account,
      at: Math.max(at, known?.at ?? 0),
      unread: unread || known?.unread === true,
    });
  }
  return [...chats.values()].sort((a, b) => b.at - a.at);
}

type Api = Pick<AccountApi, "openMessages">;
type Messages = Awaited<ReturnType<Api["openMessages"]>>;
/** Who `accounts` are, as `known` has it or read anew. */
type NamesOf = (
  accounts: readonly string[],
  known: ReadonlyMap<string, Byline>,
) => Promise<Map<string, Byline>>;

export class ConversationStore {
  readonly #drafts = new Map<string, string>();
  readonly #api: Api;
  readonly #namesOf: NamesOf;
  readonly #after: DraftClock["after"];
  #snapshot: MessagesSnapshot = {
    phase: "loading",
    conversations: [],
    people: new Map(),
    problem: null,
  };
  #opening: Promise<Messages> | null = null;
  #messages: Messages | null = null;
  readonly #listeners = new Set<() => void>();
  /** The pages in front, each with the person whose name it needs. */
  readonly #watchers = new Set<{ readonly account: string | null }>();
  /** Drops the next look, if one waits. */
  #drop = () => {};
  #quick = QUICK_LOOKS;

  constructor(api: Api, namesOf: NamesOf, after = platformClock.after) {
    this.#api = api;
    this.#namesOf = namesOf;
    this.#after = after;
  }

  getSnapshot = (): MessagesSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** What a person began to write to an account or about a story, which outlives the page. */
  draftOf(name: string): string {
    return this.#drafts.get(name) ?? "";
  }

  /** Keeps `text` as what the person began to write. A field that shows it follows. */
  write(name: string, text: string): void {
    if (text === "") this.#drafts.delete(name);
    else this.#drafts.set(name, text);
    this.#heard();
  }

  /** Looks for messages until the returned function is called, for a page in front. */
  watch(account: string | null): () => void {
    const watcher = { account };
    this.#watchers.add(watcher);
    this.#quick = QUICK_LOOKS;
    void this.look();
    return () => {
      this.#watchers.delete(watcher);
      if (this.#watchers.size === 0) this.#drop();
    };
  }

  /** Loads the messenger if no call did, sends what waits and reads what came. */
  async look(): Promise<void> {
    try {
      if (this.#messages === null) {
        this.#set({ phase: "loading", problem: null });
        this.#opening ??= this.#api.openMessages();
        this.#messages = await this.#opening;
      }
      const { conversations } = this.#snapshot;
      // What this device holds shows before the hub answers. That it holds
      // nothing says nothing yet.
      if (this.#messages.conversations.length > 0) this.#tell(this.#snapshot.problem);
      const error = await this.#messages.sync();
      if (this.#messages.conversations !== conversations) this.#quick = QUICK_LOOKS;
      this.#tell(error === null ? null : problemOf(error, "signed"));
    } catch (error: unknown) {
      if (this.#messages === null) {
        this.#opening = null;
        this.#set({ phase: "failed" });
      } else this.#tell(problemOfThrown(error));
    }
    if (this.#messages !== null) await this.#names();
    this.#drop();
    if (this.#watchers.size === 0 || this.#messages === null) return;
    const quick = this.#quick > 0 && this.#snapshot.problem === null;
    this.#quick -= 1;
    this.#drop = this.#after(quick ? QUICK_MS : SLOW_MS, () => void this.look());
  }

  /** The newest `most` lines of what the account and `account` wrote. */
  async read(account: string, most: number): Promise<Thread> {
    const messages = this.#ready();
    const all = messages.conversations.filter((one) => one.with === account);
    const lines: { readonly at: number; readonly line: ThreadLine }[] = [];
    let open: string | null = null;
    for (const { id, lines: last, state } of all) {
      const from = Math.max(last - most + 1, 1);
      const read = await messages.lines(id, from, last);
      // The hub's times and those of this device differ, and the order of a
      // conversation stands. So a line counts as no older than the one before it.
      let at = 0;
      for (const [n, line] of read.entries()) {
        at = Math.max(at, line.at);
        const place = { conversation: id, number: from + n };
        const key = `${id}-${place.number}`;
        const shown =
          line.kind === "message" && line.text !== null
            ? { ...line, text: shownText(line.text) }
            : line;
        lines.push({ at, line: { ...shown, ...place, key } });
      }
      if (state === "new" || state === "open") open = id;
      else if (last > 0) lines.push({ at, line: { key: `${id}-over`, kind: "over", state } });
    }
    lines.sort((a, b) => a.at - b.at);
    return {
      lines: lines.slice(-most).map(({ line }) => line),
      earlier: lines.length > most || all.some((one) => one.lines > most),
      open,
    };
  }

  /** The lines `numbers` of a conversation as a report names them, or `null` if one has no proof. */
  async reported(id: string, numbers: readonly number[]): Promise<ReportedMessages | null> {
    const messages = this.#ready();
    // Read again: what shows can be cut short.
    const lines = await Promise.all(numbers.map((n) => messages.lines(id, n, n)));
    return messages.reported(lines.flat());
  }

  /** The person saw every line of the conversations with `account` that the snapshot has. */
  async seen(account: string): Promise<void> {
    const { conversations } = this.#snapshot;
    for (const { id, lines, unread, ...one } of conversations) {
      if (one.with === account && unread) await this.#ready().seen(id, lines);
    }
    this.#tell(this.#snapshot.problem);
  }

  /** Starts a conversation, or says why there is none: `not_reachable` as the hub says it, without a reason. */
  async start(account: string): Promise<Problem | "not_reachable" | null> {
    const started = await this.#start(account);
    return typeof started === "string" ? null : started.failed;
  }

  /** The id of the conversation. */
  async #start(account: string): Promise<string | { failed: Problem | "not_reachable" }> {
    try {
      const started = await this.#ready().start(account);
      this.#tell(this.#snapshot.problem);
      this.#quick = QUICK_LOOKS;
      if (started.ok) return started.id;
      const { error } = started;
      return { failed: error === "not_reachable" ? error : problemOf(error, "signed") };
    } catch (error: unknown) {
      return { failed: problemOfThrown(error) };
    }
  }

  /** Writes a message down and starts to send it, unless the conversation is over. */
  async send(id: string, text: string): Promise<Problem | "over" | null> {
    const line = await this.#write(id, text, null);
    if (typeof line === "number") this.#sooner();
    return typeof line === "number" ? null : line;
  }

  /**
   * Answers a story of `account` in the conversation of the two, which it
   * starts if there is none, and says whether the hub took the message.
   * What is `written` is a line there and goes once, however often the hub's
   * answer gets lost. Anything else wrote nothing down.
   */
  async answer(account: string, story: string, text: string): Promise<StoryAnswer> {
    const id = await this.#start(account);
    if (typeof id !== "string") return id;
    const number = await this.#write(id, text, { story });
    if (typeof number !== "number") {
      return { failed: number === "over" ? { kind: "unexpected" } : number };
    }
    try {
      await this.look();
      const [line] = await this.#ready().lines(id, number, number);
      return { written: line?.kind === "message" ? line.state : "waiting" };
    } catch {
      // It is written down, and a person who reads of a failure would write it again.
      return { written: "waiting" };
    }
  }

  /** The number of the line. */
  async #write(
    id: string,
    text: string,
    replyTo: StoryRef | null,
  ): Promise<number | Problem | "over"> {
    try {
      return (await this.#ready().send(id, text, replyTo)) ?? "over";
    } catch (error: unknown) {
      const code = error instanceof Error && "code" in error ? String(error.code) : "";
      return isCommentTextCode(code) ? { kind: "message_text" } : problemOfThrown(error);
    }
  }

  async end(id: string): Promise<void> {
    await this.#ready().end(id);
    this.#sooner();
  }

  #sooner(): void {
    this.#tell(this.#snapshot.problem);
    this.#quick = QUICK_LOOKS;
    void this.look();
  }

  #ready(): Messages {
    if (this.#messages === null) throw new Error("no conversations are open");
    return this.#messages;
  }

  /** Shows the conversations as they are now. */
  #tell(problem: Problem | null): void {
    const { problem: last } = this.#snapshot;
    // The same problem again is nothing new to read out.
    const same = problem?.kind === last?.kind;
    this.#set({
      phase: "ready",
      conversations: this.#messages?.conversations ?? [],
      problem: same ? last : problem,
    });
  }

  /** Reads the names that are missing. */
  async #names(): Promise<void> {
    const { conversations, people } = this.#snapshot;
    const pages = [...this.#watchers].flatMap(({ account }) => account ?? []);
    const accounts = [...pages, ...conversations.map((one) => one.with)];
    const known = (account: string) => (people.get(account)?.kind ?? "unknown") !== "unknown";
    if (accounts.every(known)) return;
    this.#set({ people: await this.#namesOf(accounts, people) });
  }

  #set(change: Partial<MessagesSnapshot>): void {
    const next = { ...this.#snapshot, ...change };
    const keys = ["phase", "conversations", "people", "problem"] as const;
    if (keys.every((key) => next[key] === this.#snapshot[key])) return;
    this.#snapshot = next;
    this.#heard();
  }

  #heard(): void {
    for (const listener of this.#listeners) listener();
  }
}
