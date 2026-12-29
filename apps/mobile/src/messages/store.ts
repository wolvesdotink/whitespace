// The conversations of the signed-in account on this device, for the pages
// that show them. `Messages` of the client core owns what they hold; this
// loads it with the first page, asks the hub for new messages while a page is
// open, and joins the direct chats with one person to one page. A group has a
// page of its own, together with those that it took the place of.

import { ApiProblem } from "@whitespace/api-client";
import type {
  Conversation,
  Group,
  GroupRefusal,
  GroupResult,
  MessageLine,
  PhotoHalt,
  Question,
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
  /** Whether it waits for the person to say if they go on in it. */
  readonly asks?: true;
  /** Whether it asks if somebody who came back by mail is still the same person. */
  readonly asksWho?: true;
};

/** What the person has to read of a conversation before they say whether they go on in it. */
export type Asking = Question & {
  /** Whom it leaves out. */
  readonly without: string | null;
  /** Who changes the group, or `null` for nobody. Only if that is new. */
  readonly founder?: string | null;
};

/** Why a group was not started or changed, and whom that concerns as far as it is known. */
export type GroupFailure = {
  /** `waiting`: the hub did not confirm the change, and it goes out again by itself. */
  readonly failed: Problem | GroupRefusal | "name" | "waiting";
  readonly accounts: readonly string[];
};

/** What to ask before a leave, see `ConversationStore.leaving`. */
export type Leaving = { readonly others: number; readonly alone: boolean };

export type OverState = Exclude<Conversation["state"], "new" | "open">;

type ReportedMessages = NonNullable<NewReport["messages"]>;

/** Where a line stands. */
type Place = { readonly conversation: string; readonly number: number };

/** A line, or where a conversation ended, after its last line. */
export type ThreadLine = { readonly key: string } & (
  | (MessageLine & Place & { readonly picture?: Picture })
  | { readonly kind: "over"; readonly state: Exclude<OverState, "asking"> }
  /**
   * A new conversation took the place of the one before, `without` an account
   * of it or nobody: on this device, or `restored` as another one went on.
   */
  | { readonly kind: "goesOn"; readonly without: string | null; readonly restored: boolean }
  /**
   * After the last line of a direct chat that works here, and in whose place
   * another device began a new one: that device reads nothing here any more.
   */
  | { readonly kind: "moved" }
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
  /** The conversation that takes a message, or `null` without one and while one asks. */
  readonly open: string | null;
  /** The one that waits for the person to say if they go on in it, or `null`. */
  readonly asking: string | null;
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

/** Whether a new conversation can take the place of one: this device cannot go on there. */
export const isLost = ({ state }: Conversation) =>
  state === "behind" || state === "stuck" || state === "restored";

/** Whether it takes a message. The hub can still refuse one that takes the place of another. */
const isWritable = ({ state, replaces }: Conversation) =>
  state === "open" || (state === "new" && replaces === undefined);

/** Why a conversation is over, or `null` while it goes on. */
export const overOf = ({ state }: Conversation): OverState | null =>
  state === "new" || state === "open" ? null : state;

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
 * somebody else may have just brought the account in. `placeOf` says on which
 * page a conversation stands, and `asksAbout` about whom it asks.
 */
export function chatsOf(
  conversations: readonly Conversation[],
  placeOf: (one: Conversation) => string = (one) => one.with ?? one.id,
  asksAbout: (id: string) => readonly string[] = () => [],
): Chat[] {
  const chats = new Map<string, Chat>();
  for (const one of conversations) {
    const { group, at, unread } = one;
    const asks = one.state === "asking";
    const nothing = group === null ? at === null : one.lines === 0 && !isLive(one);
    if (nothing && !asks) continue;
    const place = placeOf(one);
    const known = chats.get(place);
    chats.set(place, {
      place,
      group,
      at: known?.at == null ? at : Math.max(at ?? 0, known.at),
      unread: unread || known?.unread === true,
      live: isLive(one) || known?.live === true,
      ...((asks || known?.asks) && { asks: true }),
      ...((known?.asksWho || asksAbout(one.id).length > 0) && { asksWho: true }),
    });
  }
  const last = ({ at, live, asks }: Chat) => at ?? (live || asks ? Number.MAX_SAFE_INTEGER : 0);
  return [...chats.values()].sort((a, b) => last(b) - last(a));
}

/** The accounts that a line names. */
export function accountsIn(line: ThreadLine): readonly string[] {
  switch (line.kind) {
    case "message":
    case "hidden":
      return [line.account];
    case "goesOn":
      return line.without === null ? [] : [line.without];
    case "devices":
      return [...line.added, ...line.removed].map(({ account }) => account);
    case "name":
    case "over":
    case "moved":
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
  #namesOf: NamesOf;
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
  /** See `rest`. */
  #rests = false;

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

  /** The conversation that took the place of `id` for this device, if any. */
  #next(id: string): Conversation | undefined {
    return this.#snapshot.conversations.findLast(
      (one) => one.replaces?.id === id && this.#messages?.before(one.id).includes(id),
    );
  }

  /** The group in which `id` goes on for this device, or `id` itself. A page shows both as one. */
  goesOnIn(id: string): string {
    const next = this.#next(id);
    return next === undefined ? id : this.goesOnIn(next.id);
  }

  /** On which page a conversation stands: the account of the other person, or the id of a group. */
  readonly placeOf = (one: Conversation): string => one.with ?? this.goesOnIn(one.id);

  /**
   * Under which name something for `place` is kept, so that it stays when a
   * group goes on in a new one. Of two that took the place of one group, only
   * the one whose page shows it has what was written there.
   */
  #keptFor(place: string): string {
    const known = this.#snapshot.conversations.some((one) => one.id === place);
    const [oldest] = (known && this.#messages?.before(place)) || [];
    return oldest !== undefined && this.goesOnIn(oldest) === place ? oldest : place;
  }

  /** What a person began to write to an account or about a story, which outlives the page. */
  draftOf(name: string): string {
    return this.#drafts.get(this.#keptFor(name)) ?? "";
  }

  /** Keeps `text` as what the person began to write. A field that shows it follows. */
  write(name: string, text: string): void {
    if (text === "") this.#drafts.delete(this.#keptFor(name));
    else this.#drafts.set(this.#keptFor(name), text);
    this.#heard();
  }

  photoOf(place: string): ChosenPhoto | null {
    return this.#photos.get(this.#keptFor(place)) ?? null;
  }

  /** Makes the copy of a file that goes with the next message on `page`. */
  async choosePhoto(page: string, { name, blob }: PickedPhoto): Promise<void> {
    const place = this.#keptFor(page);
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

  dropPhoto(page: string): void {
    const place = this.#keptFor(page);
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

  /**
   * From now on this only shows what the device holds: for a device that the
   * hub takes nothing from any more. It asks the hub for nothing but the names
   * that `namesOf` reads, and loads no photo. A page that is still open below
   * makes it look no more and marks nothing as seen.
   */
  rest(namesOf: NamesOf): Promise<void> {
    this.#rests = true;
    this.#namesOf = namesOf;
    this.close();
    this.#set({ uploads: new Map() });
    return this.look();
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
      const error = this.#rests ? null : await messages.sync();
      if (messages.conversations !== conversations) this.#quick = QUICK_LOOKS;
      this.#tell(error === null ? null : problemOf(error, "signed"));
    } catch (error: unknown) {
      if (this.#messages === null) this.#set({ phase: "failed" });
      else this.#tell(problemOfThrown(error));
    }
    if (this.#messages !== null) {
      if (!this.#rests) {
        void this.#upload(this.#messages);
        void this.backup.run(this.#messages);
      }
      await this.#names();
    }
    this.#drop();
    if (this.#rests || this.#watchers.size === 0 || this.#messages === null) return;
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
    const all = messages.conversations.filter((one) => this.placeOf(one) === place);
    const lines: { readonly at: number; readonly line: ThreadLine }[] = [];
    // The newest that takes a message, and the newest that asks.
    const open = all.findLast((one) => isWritable(one) && !messages.moved(one.id))?.id ?? null;
    const asking = all.findLast((one) => one.state === "asking")?.id ?? null;
    const before = (one: Conversation) => messages.before(one.id);
    /** When each ends. One that took the place of another begins no earlier than that. */
    const ends = new Map<string, number>();
    for (const one of [...all].sort((a, b) => before(a).length - before(b).length)) {
      const { id, lines: last, group } = one;
      const from = Math.max(last - most + 1, 1);
      const read = await messages.lines(id, from, last);
      const photos = read.some((line) => line.kind === "message" && line.photo !== undefined);
      const loads = photos && (await this.#wroteIn(messages, id, last));
      // The hub's times and those of this device differ, and the order of a
      // conversation stands. So a line counts as no older than the one before it.
      let at = ends.get(before(one).at(-1) ?? "") ?? 0;
      for (const [n, line] of read.entries()) {
        at = Math.max(at, line.at);
        const place = { conversation: id, number: from + n };
        const key = `${id}-${place.number}`;
        const shown =
          line.kind !== "message"
            ? line
            : {
                ...line,
                ...(line.text !== null && { text: shownText(line.text) }),
                ...(line.text !== null && !this.#rests && pictureOf(messages, line, loads)),
                // It never goes out.
                ...(this.#rests && line.state === "waiting" && { state: "late" as const }),
              };
        lines.push({ at, line: { ...shown, ...place, key } });
      }
      ends.set(id, at);
      const over = overOf(one);
      const next = this.#next(id);
      // Only who wrote there has something that perhaps did not arrive.
      if (messages.moved(id) && over === null && (await this.#wroteIn(messages, id, last))) {
        lines.push({ at, line: { key: `${id}-moved`, kind: "moved" } });
      }
      if (over === null || over === "asking") continue;
      // Nobody wrote there, and nothing stands before it.
      if (last === 0 && group === null && before(one).length === 0) continue;
      const without = next?.replaces?.without ?? null;
      const end =
        next === undefined
          ? ({ kind: "over", state: over } as const)
          : ({ kind: "goesOn", without, restored: next.restoredAsNext === true } as const);
      lines.push({ at, line: { key: `${id}-over`, ...end } });
    }
    lines.sort((a, b) => a.at - b.at);
    const shown = lines.slice(-most).map(({ line }) => line);
    for (const account of shown.flatMap(accountsIn)) this.#mentioned.add(account);
    await this.#names();
    return {
      lines: shown,
      earlier: lines.length > most || all.some((one) => one.lines > most),
      open: asking === null ? open : null,
      asking,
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
    if (this.#rests) return;
    const { conversations } = this.#snapshot;
    for (const one of conversations) {
      if (this.placeOf(one) === place && one.unread) await this.#ready().seen(one.id, one.lines);
    }
    this.#tell(this.#snapshot.problem);
  }

  /** Starts a conversation, or says why there is none: `not_reachable` as the hub says it, without a reason. */
  async start(account: string): Promise<Problem | "not_reachable" | null> {
    const started = await this.#start(account);
    if (typeof started === "string") return null;
    // The page asks about them now, which says more than a refusal.
    const { failed } = started;
    return typeof failed === "object" && failed.kind === "came_back" ? null : failed;
  }

  /** The id of the conversation. One that asks comes first, and takes no message before the answer. */
  async #start(account: string): Promise<string | { failed: Problem | "not_reachable" }> {
    try {
      const messages = this.#ready();
      const all = messages.conversations.filter(
        (one) => one.with === account && !messages.moved(one.id),
      );
      const asks = all.findLast((one) => one.state === "asking");
      if (asks !== undefined) return asks.id;
      const lost = all.some(isLive) ? undefined : all.findLast(isLost);
      const again = lost === undefined ? null : await messages.replace(lost.id);
      // Nothing takes the place of a conversation that one of the two ended, or that the hub deleted.
      const why = again === null || again.ok ? null : again.error;
      const gone = why instanceof ApiProblem && why.is("not_a_member");
      const ended = why === "account_left" || gone;
      const started = again === null || ended ? await messages.start(account) : again;
      this.#tell(this.#snapshot.problem);
      this.#quick = QUICK_LOOKS;
      if (started.ok) {
        // It takes no message yet, unlike a first conversation.
        const waits = "waiting" in started && started.waiting;
        return waits ? { failed: { kind: "unreachable" } } : started.id;
      }
      const { error } = started;
      if (error === "not_reachable") return { failed: error };
      if (error === "came_back") return { failed: { kind: "came_back" } };
      if (error === "already_replaced") return { failed: { kind: "goes_on" } };
      return {
        failed: typeof error === "string" ? { kind: "unexpected" } : problemOf(error, "signed"),
      };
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

  /** Who belonged to the group before and is not in this one yet. */
  missing(id: string): readonly string[] {
    const known = this.#snapshot.conversations.some((conversation) => conversation.id === id);
    return known ? (this.#messages?.missing(id) ?? []) : [];
  }

  /** Whom the page of a group names: who is in it or missing, and in `lines` also who left. */
  namedIn(id: string, lines: readonly ThreadLine[]): readonly string[] {
    const one = this.#snapshot.conversations.find((conversation) => conversation.id === id);
    const founder = one?.group?.founder ?? [];
    const there = [...this.members(id), ...this.missing(id)];
    return [this.#api.account, founder, there, lines.flatMap(accountsIn)].flat();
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

  /** Starts a group in the place of one in which this device cannot go on, and gives its id. */
  replace(id: string) {
    return this.#group((messages) => messages.replace(id));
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

  /** What to say of a conversation that waits for the person's answer, or `null` for any other. */
  question(id: string): Asking | null {
    const { conversations } = this.#snapshot;
    const one = conversations.find((conversation) => conversation.id === id);
    const question = one === undefined ? null : (this.#messages?.question(id) ?? null);
    if (one === undefined || question === null) return null;
    const old = conversations.find((conversation) => conversation.id === one.replaces?.id);
    const { group } = one;
    // Nobody changes who is in the messages about a request.
    const isNew = group?.thread === undefined && group?.founder !== old?.group?.founder;
    return {
      ...question,
      without: one.replaces?.without ?? null,
      ...(group !== null && (isNew || group.founder === null) && { founder: group.founder }),
    };
  }

  /** What the client core says of somebody who came back by mail, see `Messages.cameBack`. */
  cameBack(account: string) {
    return this.#messages?.cameBack(account) ?? null;
  }

  /** About whom the conversation `id` asks if they are still the same person. */
  readonly asksAbout = (id: string): readonly string[] => {
    const known = this.#snapshot.conversations.some((conversation) => conversation.id === id);
    return known ? (this.#messages?.asksAbout(id) ?? []) : [];
  };

  /** Whether `account`, about whom the group `id` asks, reads there already what the others write. */
  isInside(id: string, account: string): boolean {
    return this.#messages?.isInside(id, account) ?? false;
  }

  /** The person says that `account` is still the same person, for every conversation. */
  isThem(account: string) {
    return this.#group(async (messages) => {
      await messages.isThem(account);
      return { ok: true, id: account, waiting: false };
    });
  }

  /** The person goes on in a conversation that waited for that. */
  goOn(id: string) {
    return this.#group(async (messages) => {
      await messages.goOn(id);
      return { ok: true, id, waiting: false };
    });
  }

  /**
   * What the question before a leave of `id` says: how many `others` belong
   * together with it and are not over, each counted with what shows as one with
   * it, and whether `id` can be left `alone`. One with older ones on its page
   * cannot (messaging protocol, section 8.10).
   */
  leaving(id: string): Leaving {
    const shown = this.goesOnIn(id);
    const others = new Set<string>();
    for (const each of this.#messages?.together(id) ?? []) {
      const newest = this.goesOnIn(each);
      const one = this.#snapshot.conversations.find((conversation) => conversation.id === newest);
      if (one === undefined || newest === shown) continue;
      if (isLive(one) || isLost(one) || one.state === "asking") others.add(newest);
    }
    return { others: others.size, alone: this.#messages?.before(id).length === 0 };
  }

  /** Leaves a group for good, with every other one that belongs together with it, or this one `only`. */
  leave(id: string, only = false) {
    return this.#group(async (messages) => {
      await messages.end(id, only ? "group" : "whole");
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
    const chosen = this.photoOf(place);
    if (chosen?.kind !== "ready") return { kind: "unexpected" };
    const { blob, mediaType } = chosen.photo;
    const line = await this.#write(async (messages) => {
      const bytes = new Uint8Array(await blob.arrayBuffer());
      return messages.sendPhoto(id, { bytes, mediaType }, caption);
    });
    if (typeof line === "number" && this.photoOf(place) === chosen) this.dropPhoto(place);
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
    const { conversations } = this.#ready();
    if (conversations.some((one) => one.id === id && one.state === "asking")) {
      return { failed: { kind: "asks" } };
    }
    if (this.cameBack(account)?.asks) return { failed: { kind: "came_back" } };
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
        : [
            ...this.members(one.id),
            ...this.missing(one.id),
            ...[one.replaces?.without, this.question(one.id)?.by].flatMap((who) => who ?? []),
            ...(one.group.founder === null ? [] : [one.group.founder]),
          ];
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
