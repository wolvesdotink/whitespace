// The one place that knows whether this account follows another one. Pages
// read it and ask it to change; nothing else calls the hub for it.

import type { AccountApi } from "../session/controller";
import type { PageKind, Problem } from "../session/problems";
import { blockedKeys, isBlocked, onceUnblocked } from "./afterBlock";

export type FollowState =
  | { readonly kind: "loading" }
  /** The hub did not say. */
  | { readonly kind: "error"; readonly problem: Problem }
  /**
   * `on` is whether this account follows the other one, as the hub last
   * said. `busy` while a change runs. `problem` is why the last change was
   * refused, until the next one.
   */
  | {
      readonly kind: "ready";
      readonly on: boolean;
      readonly busy: boolean;
      readonly problem: Problem | null;
    };

const LOADING: FollowState = { kind: "loading" };

/**
 * Whether this account follows the accounts whose pages are open, by
 * account id. An entry lives while a page watches it and while a change of
 * it runs: the store keeps no list of the pages a person opened, and a
 * page opened again reads the hub again.
 *
 * `onChange` tells of each change the hub took, so the lists that hold
 * followed accounts, such as the feed, can follow it.
 */
export class FollowStore {
  readonly #api: AccountApi;
  readonly #entries = new Map<string, FollowState>();
  readonly #watchers = new Map<string, number>();
  readonly #listeners = new Set<() => void>();
  readonly #changes = new Set<(account: string, on: boolean) => void>();
  readonly #epochs = new Map<string, number>();

  constructor(api: AccountApi) {
    this.#api = api;
  }

  /** Calls `listener` with each change the hub took, until the returned function is called. */
  onChange = (listener: (account: string, on: boolean) => void): (() => void) => {
    this.#changes.add(listener);
    return () => this.#changes.delete(listener);
  };

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** The state for `account`. The same object until it changes. */
  get(account: string): FollowState {
    return this.#entries.get(account) ?? LOADING;
  }

  #set(account: string, state: FollowState): void {
    this.#entries.set(account, state);
    for (const listener of this.#listeners) listener();
  }

  /**
   * Keeps the entry of `account` while the returned function has not been
   * called, and reads it from the hub if it has none.
   */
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

  /** Reads the entry again, after the hub did not answer. */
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
    const epoch = this.#epoch(account);
    this.#set(account, LOADING);
    const answer = await this.#api.readFollow(account);
    if (this.#epoch(account) !== epoch) return;
    if (!this.#watchers.has(account)) return this.#forget(account);
    this.#set(
      account,
      answer.ok
        ? { kind: "ready", on: answer.value, busy: false, problem: null }
        : { kind: "error", problem: answer.problem },
    );
    if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
  }

  /**
   * Follows `account`, or stops following it, and resolves whether the hub
   * took it. Ignored while a change runs. `page` is the kind of page it was
   * done on, or missing for a person's.
   */
  async change(account: string, on: boolean, page?: PageKind): Promise<boolean> {
    const epoch = this.#epoch(account);
    const current = this.get(account);
    if (current.kind !== "ready" || current.busy) return false;
    this.#set(account, { ...current, busy: true, problem: null });
    const answer = await this.#api.setFollow(account, on, page);
    if (this.#epoch(account) !== epoch) return false;
    if (answer.ok) {
      this.#set(account, { kind: "ready", on, busy: false, problem: null });
      for (const listener of this.#changes) listener(account, on);
    } else {
      this.#set(account, { ...current, busy: false, problem: answer.problem });
      if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
    }
    if (!this.#watchers.has(account)) this.#forget(account);
    return answer.ok;
  }

  /** Sets the follow to false without a request, after a block ended it. */
  ended(account: string): void {
    this.#bumpEpoch(account);
    const current = this.#entries.get(account);
    if (current !== undefined) {
      this.#set(account, { kind: "ready", on: false, busy: false, problem: null });
      // A change that was out kept the entry of a closed page; its answer is dropped now.
      if (!this.#watchers.has(account)) this.#forget(account);
    }
    for (const listener of this.#changes) listener(account, false);
  }

  #epoch(account: string): number {
    return this.#epochs.get(account) ?? 0;
  }

  #bumpEpoch(account: string): void {
    this.#epochs.set(account, this.#epoch(account) + 1);
  }

  #forget(account: string): void {
    const current = this.#entries.get(account);
    if (current?.kind === "ready" && current.busy) return;
    if (this.#entries.delete(account)) {
      for (const listener of this.#listeners) listener();
    }
  }
}
