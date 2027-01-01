// How good photos and videos look on this device, and so how much data they
// take (decision 0018). The device alone knows it: no request carries it.

import type { Wish } from "@whitespace/crypto/feed";
import type { MessageId } from "@whitespace/i18n";
import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";
import { systemSavesData } from "./savesData";

export const WISHES = ["automatic", "sparing", "best"] as const satisfies readonly Wish[];

/** The name of each, in the settings and in a player. */
export const QUALITY_NAMES = {
  automatic: "quality.automatic",
  sparing: "quality.sparing",
  best: "quality.best",
} as const satisfies Record<Wish, MessageId>;

export function storedQuality(storage: KeyValue | undefined): DeviceValue<Wish> {
  return storedValue<Wish>(
    storage,
    "whitespace.quality",
    (value) => WISHES.find((wish) => wish === value) ?? null,
  );
}

/** What the person chose. Without a storage, as for a visitor, it is `automatic`. */
export class QualityChoice {
  readonly #storage: AccountValue<Wish> | null;
  readonly #listeners = new Set<() => void>();
  #wish: Wish;

  constructor(storage: AccountValue<Wish> | null = null) {
    this.#storage = storage;
    this.#wish = storage?.read() ?? "automatic";
  }

  getSnapshot = (): Wish => this.#wish;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  choose(wish: Wish): void {
    this.#wish = wish;
    this.#storage?.write(wish);
    for (const listener of this.#listeners) listener();
  }

  /** What holds now: the system's own wish to spare data counts where the person left it to the app. */
  inForce = (): Wish => (this.#wish === "automatic" && systemSavesData() ? "sparing" : this.#wish);
}
