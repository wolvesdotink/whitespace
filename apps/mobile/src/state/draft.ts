// The post being written. It lives in memory for as long as the account is
// signed in on this tab, so leaving the create tab keeps it; a reload loses
// it (see the app README, "Decisions").

import type { AccountApi, SignedText } from "../session/controller";
import type { Problem } from "../session/problems";

export type Sending =
  /** Nothing in flight. `problem` is why the last send was refused, until the text changes. */
  | { readonly kind: "idle"; readonly problem: Problem | null }
  | { readonly kind: "sending"; readonly post: SignedText }
  /**
   * The answer was lost: the hub may or may not have the post. The signed
   * post is kept, and sending again sends exactly it, so the hub publishes
   * it at most once. The text stays as it was signed until the person
   * sends again or chooses to edit.
   */
  | { readonly kind: "unknown"; readonly post: SignedText; readonly problem: Problem };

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

  /** Changes the text. Ignored while a post is in flight or its outcome is unknown. */
  setText(text: string): void {
    if (this.#draft.sending.kind !== "idle") return;
    this.#set({ ...this.#draft, text, sending: { kind: "idle", problem: null } });
  }

  setLanguage(language: string | null): void {
    if (this.#draft.sending.kind !== "idle") return;
    this.#set({ ...this.#draft, language });
  }

  /**
   * After a lost answer: drops the signed post so the text can change. If
   * the hub did publish it, a post sent after an edit is a second post; the
   * screen says so before it offers this.
   */
  edit(): void {
    if (this.#draft.sending.kind !== "unknown") return;
    this.#set({ ...this.#draft, sending: { kind: "idle", problem: null } });
  }

  /**
   * Signs the text with `language` and sends it, or sends the kept post
   * again after a lost answer. Resolves `true` once the hub has the post.
   */
  async send(language: string | null): Promise<boolean> {
    const { sending, text } = this.#draft;
    let post: SignedText;
    if (sending.kind === "unknown") {
      post = sending.post;
    } else if (sending.kind === "idle") {
      const signed = this.#api.signText(text, language);
      if (!signed.ok) {
        this.#set({ ...this.#draft, sending: { kind: "idle", problem: signed.problem } });
        return false;
      }
      post = signed.value;
    } else {
      return false;
    }
    this.#set({ ...this.#draft, language, sending: { kind: "sending", post } });
    const answer = await this.#api.publish(post);
    if (answer.ok) {
      this.#set({ ...EMPTY, language });
      this.#onPublished();
      return true;
    }
    this.#set({
      ...this.#draft,
      sending: outcomeUnknown(answer.problem)
        ? { kind: "unknown", post, problem: answer.problem }
        : { kind: "idle", problem: answer.problem },
    });
    return false;
  }
}
