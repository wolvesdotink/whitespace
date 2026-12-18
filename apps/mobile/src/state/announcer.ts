// What the app says after an action whose result a person might not see,
// such as a post published while they were on another tab, or a row that
// left a list. One region on screen reads it out politely.

import type { MessageId } from "@whitespace/i18n";

export type Announcement = {
  /** Counts up, so the same sentence twice is read twice. */
  readonly id: number;
  readonly message: MessageId;
  /** Values for the message; a name or handle comes in already isolated. */
  readonly values?: Readonly<Record<string, string | number | Date>>;
};

/** The last announcement of the account's screens. */
export class Announcer {
  #current: Announcement | null = null;
  #count = 0;
  readonly #listeners = new Set<() => void>();

  getSnapshot = (): Announcement | null => this.#current;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  say(message: MessageId, values?: Readonly<Record<string, string | number | Date>>): void {
    this.#count += 1;
    this.#current = { id: this.#count, message, ...(values !== undefined && { values }) };
    for (const listener of this.#listeners) listener();
  }
}
