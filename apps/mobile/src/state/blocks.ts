// Whether this account blocks the accounts whose pages are open. Pages
// read it and ask it to change; nothing else calls the hub for it.

import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";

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

/**
 * Whether this account blocks the accounts whose pages are open, by
 * account id. An entry lives while a page watches it and while a change
 * of it runs: the store keeps no list of the pages a person opened.
 *
 * `onChange` tells of each change the hub took, so the follow store and
 * the account page can follow it.
 */
export class BlockStore {
  readonly #api: AccountApi;
  readonly #entries = new Map<string, BlockState>();
  readonly #watchers = new Map<string, number>();
  readonly #listeners = new Set<() => void>();
  readonly #changes = new Set<(account: string, on: boolean) => void>();

  constructor(api: AccountApi) {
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

  async #read(account: string): Promise<void> {
    this.#set(account, LOADING);
    const answer = await this.#api.readBlock(account);
    if (!this.#watchers.has(account)) return this.#forget(account);
    this.#set(
      account,
      answer.ok
        ? { kind: "ready", on: answer.value, busy: false, problem: null }
        : { kind: "error", problem: answer.problem },
    );
  }

  async change(
    account: string,
    on: boolean,
  ): Promise<{ ok: true } | { ok: false; problem: Problem }> {
    const current = this.#entries.get(account);
    if (current !== undefined) {
      if (current.kind !== "ready" || current.busy)
        return { ok: false, problem: { kind: "refused" } };
      this.#set(account, { ...current, busy: true, problem: null });
    }
    const answer = await this.#api.setBlock(account, on);
    if (answer.ok) {
      if (current !== undefined) {
        this.#set(account, { kind: "ready", on, busy: false, problem: null });
      }
      for (const listener of this.#changes) listener(account, on);
      if (current !== undefined && !this.#watchers.has(account)) this.#forget(account);
      return { ok: true };
    }
    if (current !== undefined) {
      this.#set(account, { ...current, busy: false, problem: answer.problem });
      if (!this.#watchers.has(account)) this.#forget(account);
    }
    return { ok: false, problem: answer.problem };
  }

  #forget(account: string): void {
    const current = this.#entries.get(account);
    if (current?.kind === "ready" && current.busy) return;
    if (this.#entries.delete(account)) {
      for (const listener of this.#listeners) listener();
    }
  }
}
