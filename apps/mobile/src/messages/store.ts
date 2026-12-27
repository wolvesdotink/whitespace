// The conversations of the signed-in account on this device, for the pages
// that show them. `Messages` of the client core owns what they hold; this
// loads it with the first page, asks the hub for new messages while a page is
// open, and joins the direct chats with one person to one page. A group has a
// page of its own.

import type {
  Conversation,
  Group,
  GroupRefusal,
  GroupResult,
  MessageLine,
  PhotoHalt,
} from "@whitespace/crypto";
import { graphemes } from "@whitespace/ui";
import type { PostImage } from "../images/read";
import type { PhotoRefusal, PickedPhoto, PreparedPhoto } from "../photos/prepare";
import type { AccountApi, NewReport } from "../session/controller";
import { isCommentTextCode, type Problem, problemOf, problemOfThrown } from "../session/problems";
import type { Byline } from "../state/accountStores";
import { type DraftClock, platformClock } from "../state/draft";
import { BackupStore } from "./backup";

/** How long until the next look for messages: while something is written or comes, and otherwise. */
const QUICK_MS = 5_000;
const SLOW_MS = 30_000;
/** How many looks stay quick after the last message: two minutes. */
const QUICK_LOOKS = 24;
/** How many lines a search for one of this account reads at once. */
const LINES_AT_ONCE = 100;

export type MessagesSnapshot = {
  /** `failed`: the messenger did not load, or the device's store did not open. */
  readonly phase: "loading" | "failed" | "ready";
  /** Oldest first. A change gives another array. */
  readonly conversations: readonly Conversation[];
  readonly people: ReadonlyMap<string, Byline>;
  /** Why the last look for messages did not end well. */
  readonly problem: Problem | null;
  /** The photos on their way to the storage, and why others did not get there, by the key of their line. */
  readonly uploads: ReadonlyMap<string, Upload>;
};

export type Upload = "running" | PhotoHalt["reason"];

/** A person the account has messages with, or a group. */
export type Chat = {
  /** The account of the person, or the id of the group. */
  readonly place: string;
  /** `null` for a person. */
  readonly group: Group | null;
  /** When the last message came or was written, or `null` for a group without one. */
  readonly at: number | null;
  readonly unread: boolean;
  /** Whether it takes a message. */
  readonly live: boolean;
};

/** Why a group was not started or changed, and whom that concerns as far as it is known. */
export type GroupFailure = {
  /** `waiting`: the hub did not confirm the change, and it goes out again by itself. */
  readonly failed: Problem | GroupRefusal | "name" | "waiting";
  readonly accounts: readonly string[];
};

export type OverState = Exclude<Conversation["state"], "new" | "open">;

type ReportedMessages = NonNullable<NewReport["messages"]>;

/** Where a line stands. */
type Place = { readonly conversation: string; readonly number: number };

/** A line, or where a conversation ended, after its last line. */
export type ThreadLine = { readonly key: string } & (
  | (MessageLine & Place & { readonly picture?: Picture })
  | { readonly kind: "over"; readonly state: OverState }
);

/** The photo of a line. */
export type Picture = {
  readonly image: PostImage;
  /**
   * Whether it loads by itself: once this account wrote in the conversation.
   * Before that anybody could make this device load what they chose.
   */
  readonly loads: boolean;
};

/** The photo that goes with the next message to an account or a group, or why there is none. */
export type ChosenPhoto =
  | { readonly kind: "making" }
  | { readonly kind: "ready"; readonly photo: PreparedPhoto }
  | { readonly kind: "refused"; readonly name: string; readonly refusal: PhotoRefusal };

/** What became of an answer to a story, or why it is not written down. */
export type StoryAnswer =
  | { readonly written: Extract<MessageLine, { kind: "message" }>["state"] }
  | { readonly failed: Problem | "not_reachable" };

/** What the account and one person wrote to each other, or a group, oldest first. */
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

export const isLive = ({ state }: Conversation) => state === "new" || state === "open";

/** Why a conversation is over, or `null` while it goes on. */
export const overOf = ({ state }: Conversation): OverState | null =>
  state === "new" || state === "open" ? null : state;

/** On which page a conversation stands: the account of the other person, or the id of a group. */
const placeOf = (one: Conversation) => one.with ?? one.id;

/** The photo of a line for the store of images. Its message says nothing of its shape. */
function pictureOf(
  messages: Messages,
  { account, text, photo }: Extract<MessageLine, { kind: "message" }>,
  loads: boolean,
): { readonly picture?: Picture } {
  if (photo === undefined) return {};
  const image: PostImage = {
    account,
    original: photo.content_id,
    size: photo.size,
    mediaType: photo.media_type,
    locations: photo.locations,
    ratio: 1,
    altText: shownText(text ?? ""),
    hints: null,
    addresses: async () => [],
    shownBy: null,
    open: (options) => messages.openPhoto(photo, options),
  };
  return { picture: { image, loads } };
}

/**
 * The people and the groups the account has messages with, the newest message
 * first. A group without a message comes before them while it takes one:
 * somebody else may have just brought the account in.
 */
export function chatsOf(conversations: readonly Conversation[]): Chat[] {
  const chats = new Map<string, Chat>();
  for (const one of conversations) {
    const { group, at, unread } = one;
    const nothing = group === null ? at === null : one.lines === 0 && !isLive(one);
    if (nothing) continue;
    const place = placeOf(one);
    const known = chats.get(place);
    chats.set(place, {
      place,
      group,
      at: known?.at == null ? at : Math.max(at ?? 0, known.at),
      unread: unread || known?.unread === true,
      live: isLive(one) || known?.live === true,
    });
  }
  const last = ({ at, live }: Chat) => at ?? (live ? Number.MAX_SAFE_INTEGER : 0);
  return [...chats.values()].sort((a, b) => last(b) - last(a));
}

/** The accounts that a line names. */
export function accountsIn(line: ThreadLine): readonly string[] {
  switch (line.kind) {
    case "message":
    case "hidden":
      return [line.account];
    case "devices":
      return [...line.added, ...line.removed].map(({ account }) => account);
    case "name":
    case "over":
      return [];
  }
}

type Api = Pick<
  AccountApi,
  | "account"
  | "holdsMessages"
  | "newestBackup"
  | "openMessages"
  | "photos"
  | "replacement"
  | "restoreMessages"
  | "withRootKey"
>;
type Messages = Awaited<ReturnType<Api["openMessages"]>>;
/** Who `accounts` are, as `known` has it or read anew. */
type NamesOf = (
  accounts: readonly string[],
  known: ReadonlyMap<string, Byline>,
) => Promise<Map<string, Byline>>;

export class ConversationStore {
  /** The backup of these conversations. Each look for messages writes one if it is due. */
  readonly backup: BackupStore;
  readonly #drafts = new Map<string, string>();
  readonly #api: Api;
  readonly #namesOf: NamesOf;
  readonly #after: DraftClock["after"];
  #snapshot: MessagesSnapshot = {
    phase: "loading",
    conversations: [],
    people: new Map(),
    problem: null,
    uploads: new Map(),
  };
  readonly #photos = new Map<string, ChosenPhoto>();
  /** `true` for a conversation in which this account wrote, or how many lines have none of it. */
  readonly #wrote = new Map<string, true | number>();
  #uploading = false;
  readonly #stop = new AbortController();
  #opening: Promise<Messages> | null = null;
  #messages: Messages | null = null;
  readonly #listeners = new Set<() => void>();
  /** The pages in front, each with the person whose name it needs. */
  readonly #watchers = new Set<{ readonly account: string | null }>();
  /** Who stands in the lines that a page read, also after they left a group. */
  readonly #mentioned = new Set<string>();
  /** With whom a group began, until the hub confirms it and the client core says who is in it. */
  readonly #asked = new Map<string, readonly string[]>();
  /** Drops the next look, if one waits. */
  #drop = () => {};
  #quick = QUICK_LOOKS;

  constructor(api: Api, namesOf: NamesOf, after = platformClock.after) {
    this.#api = api;
    this.#namesOf = namesOf;
    this.#after = after;
    this.backup = new BackupStore(
      api,
      () => this.#open(),
      after,
      () => this.#sooner(),
    );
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

  photoOf(place: string): ChosenPhoto | null {
    return this.#photos.get(place) ?? null;
  }

  /** Makes the copy of `file` that goes with the next message to `place`. */
  async choosePhoto(place: string, { name, blob }: PickedPhoto): Promise<void> {
    this.dropPhoto(place);
    const making: ChosenPhoto = { kind: "making" };
    this.#choose(place, making);
    const prep = await this.#api.photos?.prepare(blob, null).catch(() => undefined);
    blob.release?.();
    // Another photo, or none, took its place.
    if (this.#photos.get(place) !== making) {
      if (prep?.ok) prep.photo.release();
    } else if (prep?.ok) this.#choose(place, { kind: "ready", photo: prep.photo });
    else {
      const refusal = prep?.refusal ?? { kind: "undecodable" };
      this.#choose(place, { kind: "refused", name, refusal });
    }
  }

  dropPhoto(place: string): void {
    const chosen = this.#photos.get(place);
    if (chosen?.kind === "ready") chosen.photo.release();
    this.#choose(place, null);
  }

  #choose(place: string, chosen: ChosenPhoto | null): void {
    if (chosen === null) this.#photos.delete(place);
    else this.#photos.set(place, chosen);
    this.#heard();
  }

  /** Stops the upload and frees the chosen photos, once the session is over. */
  close(): void {
    this.#stop.abort();
    this.backup.close();
    for (const place of [...this.#photos.keys()]) this.dropPhoto(place);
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

  /** The messages, once the first call loaded the messenger. The next call tries again if one fails. */
  async #open(): Promise<Messages> {
    this.#opening ??= this.#api.openMessages();
    try {
      this.#messages = await this.#opening;
      return this.#messages;
    } catch (error: unknown) {
      this.#opening = null;
      throw error;
    }
  }

  /** Loads the messenger if no call did, sends what waits and reads what came. */
  async look(): Promise<void> {
    try {
      if (this.#messages === null) this.#set({ phase: "loading", problem: null });
      const messages = await this.#open();
      const { conversations } = this.#snapshot;
      // What this device holds shows before the hub answers. That it holds
      // nothing says nothing yet.
      if (messages.conversations.length > 0) this.#tell(this.#snapshot.problem);
      const error = await messages.sync();
      if (messages.conversations !== conversations) this.#quick = QUICK_LOOKS;
      this.#tell(error === null ? null : problemOf(error, "signed"));
    } catch (error: unknown) {
      if (this.#messages === null) this.#set({ phase: "failed" });
      else this.#tell(problemOfThrown(error));
    }
    if (this.#messages !== null) {
      void this.#upload(this.#messages);
      void this.backup.run(this.#messages);
      await this.#names();
    }
    this.#drop();
    if (this.#watchers.size === 0 || this.#messages === null) return;
    const quick = this.#quick > 0 && this.#snapshot.problem === null;
    this.#quick -= 1;
    this.#drop = this.#after(quick ? QUICK_MS : SLOW_MS, () => void this.look());
  }

  /** Brings the photos that wait to the storage. A photo takes long, so nothing waits for it. */
  async #upload(messages: Messages): Promise<void> {
    if (this.#uploading || this.#stop.signal.aborted) return;
    this.#uploading = true;
    const { signal } = this.#stop;
    const show = (key: string, upload: Upload) =>
      this.#set({ uploads: new Map(this.#snapshot.uploads).set(key, upload) });
    const onStart = (id: string, line: number) => show(`${id}-${line}`, "running");
    const halts = await messages.uploadPhotos({ signal, onStart }).catch((): PhotoHalt[] => []);
    this.#uploading = false;
    if (signal.aborted) return;
    for (const { id, line, reason } of halts) show(`${id}-${line}`, reason);
    // One that never gets there is a line with another state now.
    this.#tell(this.#snapshot.problem);
    const uploads = [...this.#snapshot.uploads];
    const halted = uploads.filter(([, upload]) => upload !== "running");
    if (halted.length === uploads.length) return;
    this.#set({ uploads: new Map(halted) });
    // The messages of those that are there go with the next look.
    this.#sooner();
  }

  /**
   * The newest `most` lines of what stands on the page of `place`: the account
   * of a person or the id of a group. The snapshot then has the names in them.
   */
  async read(place: string, most: number): Promise<Thread> {
    const messages = this.#ready();
    const all = messages.conversations.filter((one) => placeOf(one) === place);
    const lines: { readonly at: number; readonly line: ThreadLine }[] = [];
    let open: string | null = null;
    for (const { id, lines: last, state, group } of all) {
      const from = Math.max(last - most + 1, 1);
      const read = await messages.lines(id, from, last);
      const photos = read.some((line) => line.kind === "message" && line.photo !== undefined);
      const loads = photos && (await this.#wroteIn(messages, id, last));
      // The hub's times and those of this device differ, and the order of a
      // conversation stands. So a line counts as no older than the one before it.
      let at = 0;
      for (const [n, line] of read.entries()) {
        at = Math.max(at, line.at);
        const place = { conversation: id, number: from + n };
        const key = `${id}-${place.number}`;
        const shown =
          line.kind === "message" && line.text !== null
            ? { ...line, text: shownText(line.text), ...pictureOf(messages, line, loads) }
            : line;
        lines.push({ at, line: { ...shown, ...place, key } });
      }
      if (state === "new" || state === "open") open = id;
      else if (last > 0 || group !== null)
        lines.push({ at, line: { key: `${id}-over`, kind: "over", state } });
    }
    lines.sort((a, b) => a.at - b.at);
    const shown = lines.slice(-most).map(({ line }) => line);
    for (const account of shown.flatMap(accountsIn)) this.#mentioned.add(account);
    await this.#names();
    return {
      lines: shown,
      earlier: lines.length > most || all.some((one) => one.lines > most),
      open,
    };
  }

  async #wroteIn(messages: Messages, id: string, last: number): Promise<boolean> {
    let known = this.#wrote.get(id) ?? 0;
    while (known !== true && known < last) {
      const to = Math.min(known + LINES_AT_ONCE, last);
      const lines = await messages.lines(id, known + 1, to);
      const own = lines.some((one) => one.kind === "message" && one.account === this.#api.account);
      known = own || to;
    }
    this.#wrote.set(id, known);
    return known === true;
  }

  /** The lines `numbers` of a conversation as a report names them, or `null` if one has no proof. */
  async reported(id: string, numbers: readonly number[]): Promise<ReportedMessages | null> {
    const messages = this.#ready();
    // Read again: what shows can be cut short.
    const lines = await Promise.all(numbers.map((n) => messages.lines(id, n, n)));
    return messages.reported(lines.flat());
  }

  /** The person saw every line on the page of `place` that the snapshot has. */
  async seen(place: string): Promise<void> {
    const { conversations } = this.#snapshot;
    for (const one of conversations) {
      if (placeOf(one) === place && one.unread) await this.#ready().seen(one.id, one.lines);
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

  /** The other people in a group, or none once it is over. They change with the conversations. */
  members(id: string): readonly string[] {
    const one = this.#snapshot.conversations.find((conversation) => conversation.id === id);
    if (one?.state === "new") return this.#asked.get(id) ?? [];
    return this.#messages?.members(id) ?? [];
  }

  /** Whom the page of a group names: who is in it, and in `lines` also who left. */
  namedIn(id: string, lines: readonly ThreadLine[]): readonly string[] {
    const one = this.#snapshot.conversations.find((conversation) => conversation.id === id);
    const founder = one?.group?.founder ?? [];
    return [this.#api.account, founder, this.members(id), lines.flatMap(accountsIn)].flat();
  }

  /**
   * Starts a group, and gives its id. One that the hub did not hear of yet
   * waits as a message does.
   */
  startGroup(
    accounts: readonly string[],
    name: string | null,
  ): Promise<{ readonly id: string } | GroupFailure> {
    return this.#group(async (messages) => {
      const started = await messages.startGroup(accounts, name);
      if (started.ok) this.#asked.set(started.id, accounts);
      return started;
    });
  }

  /** Opens the messages about an accepted request to work together, and starts their group if there is none. */
  openThread(request: string) {
    return this.#group((messages) => messages.openThread(request));
  }

  /** Brings somebody into a group that this account started. */
  invite(id: string, account: string) {
    return this.#change((messages) => messages.invite(id, [account]));
  }

  /** Takes somebody out of a group that this account started. */
  expel(id: string, account: string) {
    return this.#change((messages) => messages.expel(id, account));
  }

  /** Names a group that this account started. The members hear it with the next look. */
  rename(id: string, name: string) {
    return this.#group(async (messages) => {
      if (await messages.rename(id, name)) return { ok: true, id, waiting: false };
      return { ok: false, error: "over", accounts: [] };
    });
  }

  /** Leaves a group for good. */
  leave(id: string) {
    return this.#group(async (messages) => {
      await messages.end(id);
      return { ok: true, id, waiting: false };
    });
  }

  /** Changes who is in a group. One that waits does not show there yet. */
  async #change(change: (messages: Messages) => Promise<GroupResult>) {
    const done = await this.#group(change);
    const waits = "id" in done && done.waiting;
    return waits ? ({ failed: "waiting", accounts: [] } as const) : done;
  }

  async #group(
    change: (messages: Messages) => Promise<GroupResult>,
  ): Promise<{ readonly id: string; readonly waiting: boolean } | GroupFailure> {
    try {
      const result = await change(this.#ready());
      this.#sooner();
      if (result.ok) return result;
      const { error, accounts } = result;
      return { failed: typeof error === "string" ? error : problemOf(error, "signed"), accounts };
    } catch (error: unknown) {
      const code = error instanceof Error && "code" in error ? String(error.code) : "";
      const failed = isCommentTextCode(code) ? "name" : problemOfThrown(error);
      return { failed, accounts: [] };
    }
  }

  /** Writes a message down and starts to send it, unless the conversation is over. */
  async send(id: string, text: string): Promise<Problem | "over" | null> {
    return this.#sent(await this.#write((messages) => messages.send(id, text)));
  }

  /** The same with the photo chosen for `place`, which `caption` describes. */
  async sendPhoto(id: string, place: string, caption: string): Promise<Problem | "over" | null> {
    const chosen = this.#photos.get(place);
    if (chosen?.kind !== "ready") return { kind: "unexpected" };
    const { blob, mediaType } = chosen.photo;
    const line = await this.#write(async (messages) => {
      const bytes = new Uint8Array(await blob.arrayBuffer());
      return messages.sendPhoto(id, { bytes, mediaType }, caption);
    });
    if (typeof line === "number" && this.#photos.get(place) === chosen) this.dropPhoto(place);
    return this.#sent(line);
  }

  #sent(line: number | Problem | "over"): Problem | "over" | null {
    if (typeof line !== "number") return line;
    this.#sooner();
    return null;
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
    const number = await this.#write((messages) => messages.send(id, text, { story }));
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
    write: (messages: Messages) => Promise<number | null>,
  ): Promise<number | Problem | "over"> {
    try {
      return (await write(this.#ready())) ?? "over";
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
    const others = (one: Conversation) =>
      one.group === null
        ? [one.with]
        : [...this.members(one.id), ...(one.group.founder === null ? [] : [one.group.founder])];
    const accounts = [...pages, ...conversations.flatMap(others), ...this.#mentioned];
    const known = (account: string) => (people.get(account)?.kind ?? "unknown") !== "unknown";
    if (accounts.every(known)) return;
    this.#set({ people: await this.#namesOf(accounts, people) });
  }

  #set(change: Partial<MessagesSnapshot>): void {
    const next = { ...this.#snapshot, ...change };
    const keys = ["phase", "conversations", "people", "problem", "uploads"] as const;
    if (keys.every((key) => next[key] === this.#snapshot[key])) return;
    this.#snapshot = next;
    this.#heard();
  }

  #heard(): void {
    for (const listener of this.#listeners) listener();
  }
}
