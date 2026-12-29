import { AppState } from "react-native";

/**
 * A recovery phrase that a person typed and that one more try may need, so
 * that nobody types 24 words twice for a lost connection. It is in memory
 * alone, and gone with `drop` or once the person leaves the app or the tab.
 */
export class HeldWords {
  #words: string | null = null;
  #stop = () => {};

  get(): string | null {
    return this.#words;
  }

  hold(words: string): void {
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
