// The one place that knows whether this account likes a post or a story.
// Every screen that shows one reads it here and asks it to change. It holds
// the liker's own yes or no, never a number. What it says of a post holds for
// a story too, unless it names stories.

import type { MessageId } from "@whitespace/i18n";
import { type AccountApi, MAX_LIKES_READ, type Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { blockedKeys, isBlocked, onceUnblocked } from "./afterBlock";
import type { Announcer } from "./announcer";

export type LikeState =
  /** The hub has not answered yet. The control shows no state: "not liked" would be a claim. */
  | { readonly kind: "loading" }
  /** The read failed, so the app does not know. `retry` asks again. */
  | { readonly kind: "unread"; readonly problem: Problem }
  /**
   * `on` is what the person chose last, and what the control shows. `held`
   * is what the hub last said or took, `null` after a change whose answer
   * was lost: the hub may hold either. `sending` is the value of the
   * request that runs, if one does. `problem` is why the last change
   * failed, until the next tap.
   */
  | {
      readonly kind: "ready";
      readonly on: boolean;
      readonly held: boolean | null;
      readonly sending: boolean | null;
      readonly problem: Problem | null;
    }
  /** The hub answered that it no longer publishes the post. */
  | { readonly kind: "gone" };

const LOADING: LikeState = { kind: "loading" };

/** Where a store reads and changes likes, and of what they are. */
export type LikeSource = {
  readonly what: "post" | "story";
  /**
   * Whether the account likes each of 1 to 50 `ids`. One that the answer
   * leaves out is not known. `again` says that the person asked for it.
   */
  readonly read: (
    ids: readonly string[],
    again: boolean,
  ) => Promise<Outcome<ReadonlyMap<string, boolean>>>;
  readonly set: (id: string, on: boolean) => Promise<Outcome<null>>;
};

/** The likes of posts, which the hub is asked for by their ids. */
export const postLikes = (api: AccountApi): LikeSource => ({
  what: "post",
  read: (ids) => api.readLikes(ids),
  set: (id, on) => api.setLike(id, on),
});

const WORDS = {
  post: {
    checking: "like.checking",
    unread: "like.unread",
    added: "like.added",
    gone: "like.gone",
    notAllowed: "like.notAllowed",
  },
  story: {
    checking: "storyLike.checking",
    unread: "storyLike.unread",
    added: "storyLike.added",
    gone: "storyLike.gone",
    notAllowed: "storyLike.notAllowed",
  },
} as const satisfies Record<LikeSource["what"], Record<string, MessageId>>;

/**
 * Problems after which the hub did not change the like: it refused the
 * request before acting on it. After any other, such as a lost answer, the
 * request may have arrived.
 */
export function refusedForSure(problem: Problem): boolean {
  switch (problem.kind) {
    case "unreachable":
    case "server":
    case "unexpected":
    case "storage":
      return false;
    default:
      return true;
  }
}

/**
 * Whether this account likes the posts that screens show, by post id. An
 * entry lives while a screen shows the post and while a change of it runs:
 * the store keeps no list of the posts a person saw, and a post shown again
 * after every screen let it go is read again.
 *
 * Screens say which posts they show with `show`. Posts the store has no
 * entry for are read at once, at most 50 to a request, so the hub learns
 * which posts this account's screens list only once per post while any
 * screen shows it.
 *
 * A tap changes `on` at once. At most one request per post runs; when it
 * ends and the hub holds something else than the person chose meanwhile,
 * the store sends the choice. So two quick taps end in the state the person
 * saw last, and no request undoes a later tap.
 */
export class LikeStore {
  /** What the control says and the store announces of the likes of this kind. */
  readonly words: (typeof WORDS)[LikeSource["what"]];
  readonly #source: LikeSource;
  readonly #announcer: Announcer;
  readonly #entries = new Map<string, LikeState>();
  /** The posts each screen shows, by the screen's token. */
  readonly #shown = new Map<object, ReadonlySet<string>>();
  /** How many screens show each post. */
  readonly #watchers = new Map<string, number>();
  readonly #listeners = new Set<() => void>();
  readonly #goneListeners = new Set<(postId: string) => void>();

  constructor(source: LikeSource, announcer: Announcer) {
    this.words = WORDS[source.what];
    this.#source = source;
    this.#announcer = announcer;
  }

  /**
   * The sentence for why a like failed, under the post and announced. The
   * likes routes answer 410 `account_deleted` only about the signer, never
   * about the post's author, whose deletion is a 404: so under another
   * account's post the sentence names the person's own account.
   */
  messageOf(problem: Problem): ReturnType<typeof messageOf> {
    if (problem.kind === "account_deleted") return { id: "like.accountDeleted" };
    return problem.kind === "like_not_allowed" ? { id: this.words.notAllowed } : messageOf(problem);
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /**
   * Calls `listener` with each post the hub answered it no longer
   * publishes, so the lists that show it can take it out.
   */
  onGone = (listener: (postId: string) => void): (() => void) => {
    this.#goneListeners.add(listener);
    return () => this.#goneListeners.delete(listener);
  };

  /** The state for `postId`. The same object until it changes. */
  get(postId: string): LikeState {
    return this.#entries.get(postId) ?? LOADING;
  }

  #set(postId: string, state: LikeState): void {
    this.#entries.set(postId, state);
    for (const listener of this.#listeners) listener();
  }

  /**
   * Says that the screen `token` shows these posts now, in place of what it
   * showed before; an empty list when it closes. Posts new to the store are
   * read from the hub.
   */
  show(token: object, postIds: readonly string[]): void {
    const before = this.#shown.get(token) ?? new Set<string>();
    const now = new Set(postIds);
    if (now.size === 0) this.#shown.delete(token);
    else this.#shown.set(token, now);
    const added = [...now].filter((id) => !before.has(id));
    for (const id of added) this.#watchers.set(id, (this.#watchers.get(id) ?? 0) + 1);
    for (const id of before) {
      if (now.has(id)) continue;
      const left = (this.#watchers.get(id) ?? 1) - 1;
      if (left > 0) this.#watchers.set(id, left);
      else {
        this.#watchers.delete(id);
        this.#forget(id);
      }
    }
    void this.#read(added.filter((id) => !this.#entries.has(id)));
  }

  /** Reads again every shown post whose read failed. */
  retry(): Promise<void> {
    const unread = [...this.#entries]
      .filter(([, state]) => state.kind === "unread")
      .map(([id]) => id);
    return this.#read(unread, true);
  }

  /** Reads again what a block of this device refused, and says nothing more of a like it refused. */
  readonly #afterBlock = (): void => {
    for (const id of blockedKeys(this.#entries)) {
      const current = this.get(id);
      if (current.kind === "ready") this.#set(id, { ...current, problem: null });
    }
    void this.retry();
  };

  async #read(postIds: readonly string[], again = false): Promise<void> {
    if (postIds.length === 0) return;
    // A fresh object per read, so an answer only lands on the entry it was
    // asked for, not on one a later read made after this one was let go.
    const marks = new Map<string, LikeState>();
    for (const id of postIds) {
      const loading: LikeState = { kind: "loading" };
      marks.set(id, loading);
      this.#entries.set(id, loading);
    }
    for (const listener of this.#listeners) listener();
    const batches: string[][] = [];
    for (let at = 0; at < postIds.length; at += MAX_LIKES_READ) {
      batches.push(postIds.slice(at, at + MAX_LIKES_READ));
    }
    await Promise.all(
      batches.map(async (batch) => {
        const answer = await this.#source.read(batch, again);
        if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
        let changed = false;
        for (const id of batch) {
          if (this.#entries.get(id) !== marks.get(id)) continue;
          if (!this.#watchers.has(id)) {
            this.#entries.delete(id);
            continue;
          }
          const on = answer.ok ? answer.value.get(id) : undefined;
          this.#entries.set(
            id,
            answer.ok
              ? on === undefined
                ? { kind: "unread", problem: { kind: "unexpected" } }
                : { kind: "ready", on, held: on, sending: null, problem: null }
              : { kind: "unread", problem: answer.problem },
          );
          changed = true;
        }
        if (changed) for (const listener of this.#listeners) listener();
      }),
    );
  }

  /**
   * Sets the likes of these shown posts to false without a request, after a
   * block ended them. A like that is out ends as the hub answers it.
   */
  ended(postIds: readonly string[]): void {
    for (const id of postIds) {
      const current = this.#entries.get(id);
      if (current === undefined || current.kind === "gone") continue;
      const sending = current.kind === "ready" ? current.sending : null;
      this.#set(id, { kind: "ready", on: false, held: false, sending, problem: null });
    }
  }

  /**
   * The person's tap. On a post whose state the hub has said, it flips the
   * choice and sends it unless a request runs, whose end sends it then.
   * After a lost answer it sends the choice again. On a post whose read
   * failed it reads again. While the state loads, or for a post that is
   * gone, it does nothing.
   */
  toggle(postId: string): void {
    const current = this.get(postId);
    switch (current.kind) {
      case "loading":
      case "gone":
        return;
      case "unread":
        void this.retry();
        return;
      case "ready": {
        if (current.held === null && current.sending === null) {
          void this.#send(postId, { ...current, problem: null }, current.on);
          return;
        }
        const next = { ...current, on: !current.on, problem: null };
        if (next.sending === null && next.on !== next.held) void this.#send(postId, next, next.on);
        else this.#set(postId, next);
      }
    }
  }

  async #send(
    postId: string,
    state: Extract<LikeState, { kind: "ready" }>,
    value: boolean,
  ): Promise<void> {
    this.#set(postId, { ...state, sending: value });
    const answer = await this.#source.set(postId, value);
    const now = this.get(postId);
    // Only `#send` sets `sending`, and only one runs per post.
    if (now.kind !== "ready") return;
    if (answer.ok) {
      const held = { ...now, held: value, sending: null };
      if (held.on !== value) {
        void this.#send(postId, held, held.on);
        return;
      }
      this.#set(postId, held);
      this.#announcer.say(value ? this.words.added : "like.removed");
    } else if (answer.problem.kind === "post_gone" || answer.problem.kind === "story_gone") {
      this.#set(postId, { kind: "gone" });
      this.#announcer.say(this.words.gone);
      for (const listener of this.#goneListeners) listener(postId);
    } else {
      const { problem } = answer;
      if (isBlocked(answer)) onceUnblocked(this.#afterBlock);
      // A refusal leaves the hub as it was, and the control shows that. A
      // lost answer leaves it unknown: the control then offers to send the
      // choice again, and shows no heart that claims either.
      this.#set(
        postId,
        refusedForSure(problem)
          ? { ...now, on: now.held ?? now.on, sending: null, problem }
          : { ...now, held: null, sending: null, problem },
      );
      const { id, values } = this.messageOf(problem);
      this.#announcer.say(id, values);
    }
    if (!this.#watchers.has(postId)) this.#forget(postId);
  }

  #forget(postId: string): void {
    const current = this.#entries.get(postId);
    if (current?.kind === "ready" && current.sending !== null) return;
    if (this.#entries.delete(postId)) {
      for (const listener of this.#listeners) listener();
    }
  }
}
