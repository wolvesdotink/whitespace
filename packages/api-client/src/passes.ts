// The reading pass a signed-in reader's unsigned reads carry.

import type { ApiResult, Operation } from "./types.ts";

/** How long reads go on without asking again after the hub gave no pass. */
const PAUSE_MS = 30_000;

type FetchPass = () => Promise<ApiResult<Operation<"/identity/reading-pass", "get">>>;

/**
 * Holds the current reading pass for every client that is given it. `fetchPass`
 * is a signed `GET /identity/reading-pass`, or the staff's.
 */
export class ReadingPasses {
  readonly #fetchPass: FetchPass;
  #held: { readonly pass: string; readonly renewAt: number } | undefined;
  #fetching: Promise<void> | undefined;
  #pausedUntil = 0;

  constructor(fetchPass: FetchPass) {
    this.#fetchPass = fetchPass;
  }

  /**
   * The pass for a read, fetched first if there is none or it is time for
   * the next one. Reads that ask at the same time share one fetch.
   * `refused` is a pass the hub did not take, never answered again.
   * `undefined` when none can be fetched: the read then goes without.
   */
  async current(refused?: string): Promise<string | undefined> {
    if (refused !== undefined && this.#held?.pass === refused) this.#held = undefined;
    const now = Date.now();
    if (now >= (this.#held?.renewAt ?? 0) && now >= this.#pausedUntil) {
      this.#fetching ??= this.#renew().finally(() => {
        this.#fetching = undefined;
      });
      await this.#fetching;
    }
    return this.#held?.pass;
  }

  async #renew(): Promise<void> {
    const answer = await this.#fetchPass().catch(() => undefined);
    if (answer?.ok) {
      const { pass, renew_in } = answer.data;
      this.#held = { pass, renewAt: Date.now() + renew_in * 1000 };
    } else {
      this.#pausedUntil = Date.now() + PAUSE_MS;
    }
  }
}
