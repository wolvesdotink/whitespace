import { AppState } from "react-native";

/**
 * Recovery phrases that a person typed and that one more try may need, so
 * that nobody types 24 words twice for a lost connection. They are in memory
 * alone, and gone with `drop` or once the person leaves the app or the tab.
 */
export class HeldWords<T> {
  #words: T | null = null;
  #stop = () => {};

  get(): T | null {
    return this.#words;
  }

  hold(words: T): void {
    this.drop();
    this.#words = words;
    const left = AppState.addEventListener("change", (state) => {
      if (state === "background") this.drop();
    });
    this.#stop = () => left.remove();
  }

  drop(): void {
    this.#words = null;
    this.#stop();
    this.#stop = () => {};
  }
}
