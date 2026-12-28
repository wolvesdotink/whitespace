// The story row above the following feed: the accounts and projects this account
// follows that have a live story, in the hub's order, with the name of each one
// the row shows. The hub's answer is a hint (stories protocol section 15):
// the viewer reads and verifies an account's stories when the person opens
// them.

import type { AccountApi, Story, StoryRowAccount } from "../session/controller";
import type { Person } from "./accountStores";

/**
 * How many previews the row shows at first, and how many "More stories"
 * adds. Each costs one profile read. Twelve previews of 72 pt fill about
 * three screens of a 360 pt wide phone.
 */
export const ROW_STEP = 12;

export type StoryRowEntry = StoryRowAccount & { readonly person: Person };

export type StoryRowSnapshot = {
  /** The previews, in the hub's order, each with what names it. */
  readonly shown: readonly StoryRowEntry[];
  /** Which stories were opened when the row was read. */
  readonly opened: ReadonlySet<string>;
  /** The accounts of the hub's answer not shown yet, in its order. */
  readonly rest: readonly StoryRowAccount[];
  /** Whether the bylines of the next accounts are being read. */
  readonly loadingMore: boolean;
};

const EMPTY: StoryRowSnapshot = { shown: [], opened: new Set(), rest: [], loadingMore: false };

/**
 * The one owner of the row. Which stories are opened is not its part:
 * `OpenedStories` keeps that, and the row takes note of it for its order.
 */
export class StoryRowStore {
  #snapshot = EMPTY;
  readonly #listeners = new Set<() => void>();
  /** Counts the reads: a newer read drops the answers of the last. */
  #read = 0;
  /** The accounts dropped since the last read began: its answer may still name them. */
  readonly #dropped = new Set<string>();
  readonly #readRow: AccountApi["readStoryRow"];
  readonly #people: (entries: readonly StoryRowAccount[]) => Promise<readonly Person[]>;
  readonly #opened: () => ReadonlySet<string>;

  constructor(
    readRow: AccountApi["readStoryRow"],
    people: (entries: readonly StoryRowAccount[]) => Promise<readonly Person[]>,
    opened: () => ReadonlySet<string>,
  ) {
    this.#readRow = readRow;
    this.#people = people;
    this.#opened = opened;
  }

  getSnapshot = (): StoryRowSnapshot => this.#snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /**
   * Reads the row and the bylines of its first accounts. The row on screen
   * stays until the answer replaces it. A read that fails empties the row:
   * no row shows, and no error of its own.
   */
  async read(): Promise<void> {
    const read = ++this.#read;
    this.#dropped.clear();
    const answer = await this.#readRow();
    if (read !== this.#read) return;
    if (!answer.ok) {
      this.#set(EMPTY);
      return;
    }
    const first = answer.value.slice(0, ROW_STEP);
    const shown = await this.#entries(first);
    if (read !== this.#read) return;
    this.#show(shown, answer.value.slice(ROW_STEP), this.#opened());
  }

  /**
   * Takes `account` out of the row, also out of the answer of a read that
   * runs: this account no longer follows it. A step of "More stories" that
   * runs is dropped, and the next press asks again.
   */
  drop(account: string): void {
    this.#dropped.add(account);
    const { shown, rest, opened } = this.#snapshot;
    if ([...shown, ...rest].some((entry) => entry.account === account))
      this.#show(shown, rest, opened);
  }

  #show(
    shown: readonly StoryRowEntry[],
    rest: readonly StoryRowAccount[],
    opened: ReadonlySet<string>,
  ): void {
    const kept = (entry: StoryRowAccount) => !this.#dropped.has(entry.account);
    this.#set({ shown: shown.filter(kept), opened, rest: rest.filter(kept), loadingMore: false });
  }

  /**
   * Shows the next accounts of the answer, once their bylines are read. A
   * row that a read replaced or emptied meanwhile keeps nothing of them:
   * every answer makes its own `rest`.
   */
  async more(): Promise<void> {
    const { rest, loadingMore } = this.#snapshot;
    if (loadingMore || rest.length === 0) return;
    this.#set({ ...this.#snapshot, loadingMore: true });
    const next = await this.#entries(rest.slice(0, ROW_STEP));
    if (this.#snapshot.rest !== rest) return;
    this.#set({
      shown: [...this.#snapshot.shown, ...next],
      opened: this.#snapshot.opened,
      rest: rest.slice(ROW_STEP),
      loadingMore: false,
    });
  }

  async #entries(accounts: readonly StoryRowAccount[]): Promise<StoryRowEntry[]> {
    const people = await this.#people(accounts);
    return accounts.flatMap((entry, i) => {
      const person = people[i];
      return person === undefined ? [] : [{ ...entry, person }];
    });
  }

  #set(snapshot: StoryRowSnapshot): void {
    this.#snapshot = snapshot;
    for (const listener of this.#listeners) listener();
  }
}

/**
 * The own live stories, for the first preview of the row. The viewer of the own
 * stories says what it read and what the person deleted there, so the row knows
 * of a new story without a read of its own.
 */
export class OwnStories {
  #stories: readonly Story[] = [];
  readonly #listeners = new Set<() => void>();
  /** Counts what was read or said: the answer of an older read is dropped. */
  #change = 0;
  readonly #read: () => ReturnType<AccountApi["readStories"]>;

  constructor(read: () => ReturnType<AccountApi["readStories"]>) {
    this.#read = read;
  }

  getSnapshot = (): readonly Story[] => this.#stories;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** A read that fails changes nothing: a story that ends stops showing by itself. */
  async read(): Promise<void> {
    const change = ++this.#change;
    const answer = await this.#read();
    if (answer.ok && change === this.#change) this.set(answer.value.stories);
  }

  /** The person deleted the story `id`. */
  drop(id: string): void {
    this.set(this.#stories.filter((story) => story.id !== id));
  }

  set(stories: readonly Story[]): void {
    this.#change++;
    this.#stories = stories;
    for (const listener of this.#listeners) listener();
  }
}
