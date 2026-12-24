// What this device showed and has not told the hub yet. The hub adds one to
// a number for each post and story and keeps nothing else (posts README,
// "Views"), so nothing here goes to the device's storage either.

import { AppState } from "react-native";
import type { AccountApi, SeenKind } from "../session/controller";
import { type DraftClock, platformClock } from "./draft";

/** How long the first of a batch waits for others. */
export const BATCH_MS = 30_000;
/** How long showing the same again reports nothing, as the hub counts nothing then. */
export const AGAIN_MS = 600_000;
/** How many ids one report holds, as the hub takes them. */
const MAX_REPORTED = 50;

/**
 * Collects the posts and the stories the screens showed and reports them
 * together, so that a feed sends no request per post and the hub learns
 * neither their order nor how long each was on screen: 30 seconds after the
 * first of a batch, at 50 of a kind, or when the app leaves the front.
 *
 * A report goes out once. One that fails is lost: sent again, it could count
 * twice.
 */
export class SeenStore {
  readonly #api: Pick<AccountApi, "reportSeen">;
  readonly #clock: DraftClock;
  readonly #waiting: Record<SeenKind, Set<string>> = { posts: new Set(), stories: new Set() };
  /** When each content was last seen here, oldest first. */
  readonly #recent = new Map<string, number>();
  #stop: (() => void) | null = null;

  constructor(api: Pick<AccountApi, "reportSeen">, clock: DraftClock = platformClock) {
    this.#api = api;
    this.#clock = clock;
  }

  /** Takes a post or a story that was on screen long enough to count. */
  saw(kind: SeenKind, id: string): void {
    const now = this.#clock.now();
    for (const [old, at] of this.#recent) {
      if (now - at < AGAIN_MS) break;
      this.#recent.delete(old);
    }
    if (this.#recent.has(id)) return;
    this.#recent.set(id, now);
    this.#waiting[kind].add(id);
    if (this.#waiting[kind].size >= MAX_REPORTED) this.#send();
    else this.#stop ??= this.#start();
  }

  /** Forgets what waits, once the session no longer hands the account out. */
  end(): void {
    this.#stop?.();
    this.#stop = null;
    for (const ids of Object.values(this.#waiting)) ids.clear();
  }

  #start(): () => void {
    const cancel = this.#clock.after(BATCH_MS, () => this.#send());
    const leaving = AppState.addEventListener("change", (state) => {
      if (state === "background") this.#send();
    });
    return () => {
      cancel();
      leaving.remove();
    };
  }

  #send(): void {
    const { posts, stories } = this.#waiting;
    // Sorted, so the order says nothing about what the person saw first.
    const batches = [
      ["posts", [...posts].sort()],
      ["stories", [...stories].sort()],
    ] as const;
    this.end();
    for (const [kind, ids] of batches) if (ids.length > 0) void this.#api.reportSeen(kind, ids);
  }
}
