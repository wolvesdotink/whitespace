// The post being written. It lives in memory for as long as the account is
// signed in on this tab, so leaving the create tab keeps it; a reload loses
// it (see the app README, "Decisions").

import type { AccountApi, SignedText } from "../session/controller";
import type { Problem } from "../session/problems";

export type Sending =
  /** Nothing in flight. `problem` is why the last send was refused, until the text changes. */
  | { readonly kind: "idle"; readonly problem: Problem | null }
  /** A post signed now and sent for the first time. */
  | { readonly kind: "sending"; readonly post: SignedText }
  /**
   * The answer was lost: the hub may or may not have the post. The signed
   * post is kept, and sending again sends exactly it, so the hub publishes
   * it at most once. Only the hub taking the post, the hub saying it
   * deleted it, or the hub answering that it has no post with the kept
   * post's id leaves this state; any other refusal keeps the post and
   * replaces `problem`. The text stays as it was signed until then.
   */
  | { readonly kind: "unknown"; readonly post: SignedText; readonly problem: Problem }
  /** The kept post of `unknown`, sent again. */
  | { readonly kind: "resending"; readonly post: SignedText }
  /** The person chose to edit: the app asks the hub whether it has the kept post. */
  | { readonly kind: "checking"; readonly post: SignedText }
  /** The hub took the last post, and the text is empty again. Typing leaves this state. */
  | { readonly kind: "published" };

export type Draft = {
  readonly text: string;
  /**
   * The language tag the post carries, `null` for none. `undefined` until
   * the person chooses: the composer then offers the device's language.
   */
  readonly language: string | null | undefined;
  readonly sending: Sending;
};

const EMPTY: Draft = { text: "", language: undefined, sending: { kind: "idle", problem: null } };

/** Problems after which the hub may hold the post: nothing or no readable answer came back. */
function outcomeUnknown(problem: Problem): boolean {
  return problem.kind === "unreachable" || problem.kind === "server";
}

/**
 * Where a refused send leaves the post. A post sent for the first time
 * that the hub refused with a readable answer is not on the hub. A post
 * whose outcome was unknown stays unknown: a refusal of the copy says
 * nothing about the first send.
 */
function afterRefusal(from: "sending" | "resending", post: SignedText, problem: Problem): Sending {
  if (from === "sending" && !outcomeUnknown(problem)) return { kind: "idle", problem };
  return { kind: "unknown", post, problem };
}

export class DraftStore {
  #draft: Draft = EMPTY;
  readonly #listeners = new Set<() => void>();
  readonly #api: AccountApi;
  readonly #onPublished: () => void;

  constructor(api: AccountApi, onPublished: () => void) {
    this.#api = api;
    this.#onPublished = onPublished;
  }

  getSnapshot = (): Draft => this.#draft;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #set(draft: Draft): void {
    this.#draft = draft;
    for (const listener of this.#listeners) listener();
  }

  /** Whether the text is open to change: nothing is in flight or kept. */
  #open(): boolean {
    const { kind } = this.#draft.sending;
    return kind === "idle" || kind === "published";
  }

  /** Changes the text. Ignored while a post is in flight or its outcome is unknown. */
  setText(text: string): void {
    if (!this.#open()) return;
    this.#set({ ...this.#draft, text, sending: { kind: "idle", problem: null } });
  }

  setLanguage(language: string | null): void {
    if (!this.#open()) return;
    this.#set({ ...this.#draft, language });
  }

  /**
   * After a lost answer: asks the hub for the kept post before the text
   * opens, since an edited post would be a second one. If the hub has it,
   * it is published and the draft empties; if the hub answers that it has
   * no such post, the text opens. Any other answer says nothing about the
   * post: the draft stays `unknown` with the problem.
   */
  async edit(): Promise<void> {
    const { sending } = this.#draft;
    if (sending.kind !== "unknown") return;
    const { post } = sending;
    this.#set({ ...this.#draft, sending: { kind: "checking", post } });
    const answer = await this.#api.readOwnPost(post.postId);
    if (!answer.ok) {
      this.#set({ ...this.#draft, sending: { kind: "unknown", post, problem: answer.problem } });
    } else if (answer.value === null) {
      this.#set({ ...this.#draft, sending: { kind: "idle", problem: null } });
    } else if (answer.value.kind !== "unverified" && answer.value.id === post.postId) {
      this.#published();
    } else {
      const problem = { kind: "unexpected" } as const;
      this.#set({ ...this.#draft, sending: { kind: "unknown", post, problem } });
    }
  }

  #published(): void {
    this.#set({ ...EMPTY, language: this.#draft.language, sending: { kind: "published" } });
    this.#onPublished();
  }

  /**
   * Signs the text with `language` and sends it, or sends the kept post
   * again after a lost answer. Resolves `true` once the hub has the post.
   */
  async send(language: string | null): Promise<boolean> {
    const { sending, text } = this.#draft;
    let next: Extract<Sending, { kind: "sending" | "resending" }>;
    switch (sending.kind) {
      case "unknown":
        next = { kind: "resending", post: sending.post };
        break;
      case "idle":
      case "published": {
        const signed = this.#api.signText(text, language);
        if (!signed.ok) {
          this.#set({ ...this.#draft, sending: { kind: "idle", problem: signed.problem } });
          return false;
        }
        next = { kind: "sending", post: signed.value };
        this.#set({ ...this.#draft, language });
        break;
      }
      case "sending":
      case "resending":
      case "checking":
        return false;
    }
    this.#set({ ...this.#draft, sending: next });
    const answer = await this.#api.publish(next.post);
    if (answer.ok) {
      this.#published();
      return true;
    }
    if (answer.problem.kind === "post_deleted") {
      // The post was published and deleted since: nothing is left to send.
      this.#set({
        ...EMPTY,
        language: this.#draft.language,
        sending: { kind: "idle", problem: answer.problem },
      });
      return false;
    }
    this.#set({ ...this.#draft, sending: afterRefusal(next.kind, next.post, answer.problem) });
    return false;
  }
}
