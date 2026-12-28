// Whether this account blocks the accounts whose pages are open, and which
// accounts it blocks, so lists the hub answers the same to everybody leave
// them out. Pages ask it for a change, and nothing else sends one.

import type { AccountsPage, BlocksApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { blockedKeys, isBlocked, onceUnblocked } from "./afterBlock";
import type { PageReader } from "./pagedList";

export type BlockState =
  | { readonly kind: "loading" }
  | { readonly kind: "error"; readonly problem: Problem }
  | {
      readonly kind: "ready";
      readonly on: boolean;
      readonly busy: boolean;
      readonly problem: Problem | null;
    };

const LOADING: BlockState = { kind: "loading" };

/** Pages of 100 that hold every block the hub allows, 5,000. */
const BLOCKS_PAGES = 50;

/**
 * Whether this account blocks the accounts whose pages are open, by
 * account id. An entry lives only while a page watches it: the store
 * keeps no list of the pages a person opened. Beside them it holds every
 * account this one blocks (`readAll`).
 *
 * `onChange` tells of each change the hub took, and of each block or lift
 * this device learned of with a page, so what it ends leaves the screens.
 */
export class BlockStore {
  readonly #api: BlocksApi;
  readonly #entries = new Map<string, BlockState>();
  readonly #watchers = new Map<string, number>();
  readonly #listeners = new Set<() => void>();
  readonly #changes = new Set<(account: string, on: boolean) => void>();
  /** The accounts whose change is out, watched or not. */
  readonly #busy = new Set<string>();
  /** Per account, how many changes the hub took: a read that began before one must not undo it. */
  readonly #taken = new Map<string, number>();
  /** Every account this one blocks, or `null` until the hub told them all. */
  #blocked: Set<string> | null = null;
  #reading: Promise<Problem | null> | null = null;
  /** What the hub said of single accounts since the last read of all began: its pages may be older. */
  readonly #since = new Map<string, boolean>();

  constructor(api: BlocksApi) {
    this.#api = api;
  }

  onChange = (listener: (account: string, on: boolean) => void): (() => void) => {
    this.#changes.add(listener);
    return () => this.#changes.delete(listener);
  };

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  get(account: string): BlockState {
    return this.#entries.get(account) ?? LOADING;
  }

  #set(account: string, state: BlockState): void {
    this.#entries.set(account, state);
    for (const listener of this.#listeners) listener();
  }

  watch(account: string): () => void {
    this.#watchers.set(account, (this.#watchers.get(account) ?? 0) + 1);
    if (!this.#entries.has(account)) void this.#read(account);
    return () => {
      const left = (this.#watchers.get(account) ?? 1) - 1;
      if (left > 0) {
        this.#watchers.set(account, left);
        return;
      }
      this.#watchers.delete(account);
      this.#forget(account);
    };
  }

  retry(account: string): Promise<void> {
    return this.#read(account);
  }

  /** Reads again what a block of this device refused, and says nothing more of a change it refused. */
  readonly #afterBlock = (): void => {
    for (const account of blockedKeys(this.#entries)) {
      const current = this.get(account);
      if (current.kind === "ready") this.#set(account, { ...current, problem: null });
      else void this.#read(account);
    }
  };

  async #read(account: string): Promise<void> {
    const taken = this.#taken.get(account) ?? 0;
    this.#set(account, LOADING);
    const answer = await this.#api.readBlock(account);
    // A change the hub took meanwhile set the entry: this answer may be older.
    if ((this.#taken.get(account) ?? 0) !== taken) return;
    if (!this.#watchers.has(account)) return this.#forget(account);
    this.#set(
      account,
      answer.ok
        ? { kind: "ready", on: answer.value, busy: this.#busy.has(account), problem: null }
        : { kind: "error", problem: answer.problem },
    );
    if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
    if (answer.ok && answer.value !== (this.#blocked?.has(account) ?? false)) {
      this.#tell(account, answer.value);
    }
  }

  /** Keeps that `account` is blocked or not, and tells the listeners of `onChange`. */
  #tell(account: string, on: boolean): void {
    this.#since.set(account, on);
    if (on) this.#blocked?.add(account);
    else this.#blocked?.delete(account);
    for (const listener of this.#changes) listener(account, on);
  }

  /**
   * Reads every account this one blocks, and answers why it could not. A
   * failed read keeps what an earlier one found.
   */
  readAll(): Promise<Problem | null> {
    this.#reading ??= this.#readPages().finally(() => {
      this.#reading = null;
    });
    return this.#reading;
  }

  async #readPages(): Promise<Problem | null> {
    this.#since.clear();
    const found = new Set<string>();
    let cursor: string | null = null;
    let pages = 0;
    do {
      if (pages === BLOCKS_PAGES) return { kind: "server" };
      pages += 1;
      const answer: Outcome<AccountsPage> = await this.#api.readBlocks(cursor, 100);
      if (!answer.ok) return answer.problem;
      for (const account of answer.value.accounts) found.add(account);
      cursor = answer.value.nextCursor;
    } while (cursor !== null);
    for (const [account, on] of this.#since) {
      if (on) found.add(account);
      else found.delete(account);
    }
    this.#blocked = found;
    return null;
  }

  /**
   * Waits until it is known which accounts this one blocks, and answers why
   * it is not. Without an answer no list may show what `has` would leave out.
   */
  async known(): Promise<Problem | null> {
    const problem = await (this.#reading ?? (this.#blocked === null ? this.readAll() : null));
    return this.#blocked === null ? problem : null;
  }

  /** Whether this account blocks `account`, once that is `known`. */
  has(account: string): boolean {
    return this.#blocked?.has(account) === true;
  }

  /**
   * `read` without the items of the accounts this one blocks. While those
   * are not known it answers the problem instead, so none shows by mistake.
   * A read of them ends first: beside the unsigned `read`, the signed one
   * would name its reader. A page that held nothing else reads on, so it
   * never looks like the end.
   */
  leaveOut<T, M>(authorOf: (item: T) => string | null, read: PageReader<T, M>): PageReader<T, M> {
    return async (cursor) => {
      const problem = await this.known();
      if (problem !== null) return { ok: false, problem };
      let page = await read(cursor);
      while (page.ok) {
        const { nextCursor } = page.value;
        const items = page.value.items.filter((item) => {
          const author = authorOf(item);
          return author === null || !this.has(author);
        });
        if (items.length > 0 || nextCursor === null) {
          return { ok: true, value: { ...page.value, items } };
        }
        page = await read(nextCursor);
      }
      return page;
    };
  }

  /**
   * Blocks `account` or lifts the block, for a watched account or one no
   * page watches, whatever its read says so far. While a change of the
   * same account runs it sends nothing and answers with no problem: the
   * hub refused nothing.
   */
  async change(
    account: string,
    on: boolean,
  ): Promise<{ ok: true } | { ok: false; problem: Problem | null }> {
    if (this.#busy.has(account)) return { ok: false, problem: null };
    this.#busy.add(account);
    const before = this.#entries.get(account);
    if (before?.kind === "ready") this.#set(account, { ...before, busy: true, problem: null });
    const answer = await this.#api.setBlock(account, on);
    this.#busy.delete(account);
    if (answer.ok) {
      this.#taken.set(account, (this.#taken.get(account) ?? 0) + 1);
      // The page may have opened or closed while the change was out.
      if (this.#watchers.has(account)) {
        this.#set(account, { kind: "ready", on, busy: false, problem: null });
      } else {
        this.#forget(account);
      }
      this.#tell(account, on);
      return { ok: true };
    }
    if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
    const now = this.#entries.get(account);
    if (now?.kind === "ready") this.#set(account, { ...now, busy: false, problem: answer.problem });
    if (!this.#watchers.has(account)) this.#forget(account);
    return { ok: false, problem: answer.problem };
  }

  #forget(account: string): void {
    if (this.#entries.delete(account)) {
      for (const listener of this.#listeners) listener();
    }
  }
}
