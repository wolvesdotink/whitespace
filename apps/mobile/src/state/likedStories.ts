// The live stories this account likes. The app reads them all as it starts and
// with the feed's first page, and answers the viewer from here: a signed
// request for one story, beside the unsigned read of an account's stories,
// would tell the hub who reads them.

import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { type LikeSource, refusedForSure } from "./likes";

/** More pages than the likes of one day fill; a hub that sends more is broken. */
const MOST_PAGES = 50;

export class LikedStories implements LikeSource {
  readonly what = "story";
  readonly #api: AccountApi;
  /** The ids, or `null` until the hub named them all. */
  #liked: Set<string> | null = null;
  /** The stories whose last change lost its answer, so nobody knows what the hub holds. */
  readonly #unsure = new Set<string>();
  /** The changes the hub took since the read that runs began: its pages may be older. */
  readonly #since = new Map<string, boolean>();
  #reading: Promise<Problem | null> | null = null;

  constructor(api: AccountApi) {
    this.#api = api;
  }

  /** Reads them all, and answers why it could not. A failed read keeps what an earlier one found. */
  readAll(): Promise<Problem | null> {
    this.#reading ??= this.#readPages().finally(() => {
      this.#reading = null;
    });
    return this.#reading;
  }

  async #readPages(): Promise<Problem | null> {
    this.#since.clear();
    const unsure = [...this.#unsure];
    const found = new Set<string>();
    let cursor: string | null = null;
    for (let pages = 0; pages < MOST_PAGES; pages += 1) {
      const answer: Awaited<ReturnType<AccountApi["readLikedStories"]>> =
        await this.#api.readLikedStories(cursor);
      if (!answer.ok) return answer.problem;
      for (const id of answer.value.ids) found.add(id);
      cursor = answer.value.nextCursor;
      if (cursor !== null) continue;
      for (const [id, on] of this.#since) {
        if (on) found.add(id);
        else found.delete(id);
      }
      this.#liked = found;
      for (const id of unsure) this.#unsure.delete(id);
      return null;
    }
    return { kind: "server" };
  }

  /**
   * Which of `ids` the account likes, by what the app knows. It asks the hub
   * only on a tap (`again`). A story it knows nothing of is left out.
   */
  async read(
    ids: readonly string[],
    again: boolean,
  ): Promise<Outcome<ReadonlyMap<string, boolean>>> {
    const problem = again || this.#reading !== null ? await this.readAll() : null;
    const liked = this.#liked;
    if (liked === null) return { ok: false, problem: problem ?? { kind: "unexpected" } };
    const known = ids.filter((id) => !this.#unsure.has(id));
    return { ok: true, value: new Map(known.map((id) => [id, liked.has(id)])) };
  }

  async set(id: string, on: boolean): Promise<Outcome<null>> {
    const answer = await this.#api.setStoryLike(id, on);
    if (answer.ok) {
      this.#since.set(id, on);
      this.#unsure.delete(id);
      if (on) this.#liked?.add(id);
      else this.#liked?.delete(id);
    } else if (!refusedForSure(answer.problem)) this.#unsure.add(id);
    return answer;
  }
}
