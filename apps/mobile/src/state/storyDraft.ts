// The story being written. It lives in memory for as long as the account is
// signed in on this tab, so leaving the writer keeps it; a reload loses it
// (see the app README, "Decisions"). This store is the one owner of the
// text, the language, the signed story kept for "Try again" and the request
// that publishes it.

import type { SignedStory } from "@whitespace/crypto";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { Announcer } from "./announcer";

export type StoryDraft = {
  readonly text: string;
  /**
   * The language tag the story carries, `null` for none. `undefined` until
   * the person chooses: the writer then offers the device's language.
   */
  readonly language: string | null | undefined;
  /** A request runs; nothing changes until it ends. */
  readonly sending: boolean;
  /** Why the last send ended without the hub's yes, until the story changes. */
  readonly problem: Problem | null;
  /**
   * The story signed for the text and language, held after a send that did
   * not end in the hub's yes: the hub may hold it, so the next press sends
   * the same bytes, which name the same story.
   */
  readonly kept: SignedStory | null;
  /**
   * The last story sent may be published: a send of it ended without an
   * answer, and no answer since said the hub does not hold it. With `kept`,
   * "Try again" settles it; without, the person changed the story, and the
   * next press may make a second one.
   */
  readonly unanswered: boolean;
};

const EMPTY: StoryDraft = {
  text: "",
  language: undefined,
  sending: false,
  problem: null,
  kept: null,
  unanswered: false,
};

/**
 * Whether the signed story is kept for the next press. It is dropped only
 * after a refusal that holds for these bytes whatever the hub holds: its
 * text rules, a story signed too long ago or ahead of the hub's clock, a
 * deleted account, a device the hub no longer accepts. After anything
 * else it is kept, also after a refusal of the request alone, such as a
 * clock the hub refuses: an earlier try may have reached the hub, and
 * signing anew would then make a second story.
 *
 * A retry of a story the hub published gets its first record until the
 * story ends, and one it never published is `expired` from 300 seconds
 * after its created at on (stories protocol, section 10): so `story_stale`
 * after a lost answer also says the story is not live.
 */
function keepsStory(problem: Problem): boolean {
  switch (problem.kind) {
    case "story_text":
    case "story_stale":
    case "account_deleted":
    case "device_not_accepted":
      return false;
    default:
      return true;
  }
}

/** Problems that leave open whether the request reached the hub. */
function unanswered(problem: Problem): boolean {
  switch (problem.kind) {
    case "unreachable":
    case "server":
    case "unexpected":
    case "storage":
      return true;
    default:
      return false;
  }
}

export class StoryDraftStore {
  #draft: StoryDraft = EMPTY;
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #announcer: Announcer;
  /** Stops the request when the session ends; leaving the writer does not. */
  readonly #stop = new AbortController();

  constructor(api: AccountApi, announcer: Announcer) {
    this.#api = api;
    this.#announcer = announcer;
  }

  getSnapshot = (): StoryDraft => this.#draft;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(next: StoryDraft): void {
    this.#draft = next;
    for (const listener of this.#listeners) listener();
  }

  /** A change of the person's: another story, so the kept one and the last problem go. */
  #edit(change: Pick<StoryDraft, "text"> | Pick<StoryDraft, "language">): void {
    if (this.#draft.sending || this.#stop.signal.aborted) return;
    this.#set({ ...this.#draft, ...change, problem: null, kept: null });
  }

  setText(text: string): void {
    this.#edit({ text });
  }

  setLanguage(language: string | null): void {
    this.#edit({ language });
  }

  /**
   * Signs the story, unless one is kept, and sends it. The request goes on
   * when the writer is left, so the store learns the answer. Resolves to
   * whether the hub took it; the draft is then empty again, and `published`
   * is set.
   */
  async publish(language: string | null, published: { set(): void }): Promise<boolean> {
    const draft = this.#draft;
    if (draft.sending || this.#stop.signal.aborted) return false;
    let story = draft.kept;
    let mayHold = draft.unanswered;
    if (story === null) {
      const signed = this.#api.signStory(draft.text, language);
      if (!signed.ok) return this.#fail(signed.problem, null, mayHold);
      story = signed.value;
      // The person read the sentence about a second story and pressed.
      mayHold = false;
    }
    this.#set({ ...draft, sending: true, problem: null });
    const answer = await this.#api.publishStory(story, this.#stop.signal);
    if (this.#stop.signal.aborted) return false;
    if (!answer.ok) {
      const keep = keepsStory(answer.problem);
      return this.#fail(
        answer.problem,
        keep ? story : null,
        keep && (mayHold || unanswered(answer.problem)),
      );
    }
    this.#set(EMPTY);
    published.set();
    this.#announcer.say("storyWriter.published");
    return true;
  }

  #fail(problem: Problem, kept: SignedStory | null, mayHold: boolean): false {
    this.#set({ ...this.#draft, sending: false, problem, kept, unanswered: mayHold });
    const { id, values } = messageOf(problem);
    this.#announcer.say(id, values);
    return false;
  }

  /** Ends the store with the session that made it: the request stops and the story goes. */
  end(): void {
    this.#stop.abort();
    this.#set(EMPTY);
  }
}
