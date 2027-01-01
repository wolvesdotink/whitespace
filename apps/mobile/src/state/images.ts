// The one owner of downloaded images for one signed-in account. Every
// screen that shows an image asks here, so an image seen in the feed is not
// fetched again on the author's page, and nothing else holds a copy of the
// bytes or of their address.

import type { ProviderGate, ProviderHeard } from "@whitespace/crypto";
import type { DecodedImage, ImageFailure, ImageRead, PostImage } from "../images/read";
import { canRetry } from "../images/read";
import { NodeChoices } from "./nodeChoices";
import { QualityChoice } from "./quality";

/** What a screen shows in the place of one image. */
export type ImageState =
  /** Not fetched: no screen shows it, or it left the screen before it arrived. */
  | { readonly kind: "waiting" }
  /** Wanted, and on its way or waiting for a free download. */
  | { readonly kind: "loading" }
  /** Kept at the storage node `provider`, which hears nothing before the person says yes (`NodeChoices`), at a hub without a relay. */
  | { readonly kind: "asks"; readonly provider: string }
  | {
      readonly kind: "shown";
      readonly uri: string;
      /** The size the platform decoded. */
      readonly width: number;
      readonly height: number;
      /** Whether the hub's hints agree with that size, so their placeholder may stay behind it. */
      readonly hintsFit: boolean;
    }
  | { readonly kind: "failed"; readonly failure: ImageFailure; readonly retry: boolean };

/**
 * The store's leave to ask a provider, as the client core's `ProviderGate`.
 * `node` says whether the provider is a storage node, somebody's own
 * computer, and not the hub's storage.
 */
export type ImageGate = (
  provider: string,
  node: boolean,
  signal?: AbortSignal,
) => ReturnType<ProviderGate>;

/**
 * How a player may load what lies at the storage nodes of one account: each
 * piece waits for `gate`. Where that refuses and `isRelayed` says so, it comes
 * through the hub's relay. `notRelayed` hears that the relay could not bring
 * it, and `relayIsOff` that the hub has none.
 */
export type RecordingWay = {
  readonly gate: ImageGate;
  readonly isRelayed: (provider: string) => boolean;
  readonly notRelayed: (provider: string) => void;
  readonly relayIsOff: () => void;
};

/** Reads one image. The read asks no provider before `gate` gives it leave. */
export type ReadImage = (
  image: PostImage,
  signal: AbortSignal,
  gate: ImageGate,
) => Promise<ImageRead>;

/**
 * Reads one image from the storage node `provider` through the hub's relay,
 * so whoever runs the node does not see this device's address. `null` when
 * the hub has no relay.
 */
export type RelayImage = (
  image: PostImage & { readonly shownBy: NonNullable<PostImage["shownBy"]> },
  provider: string,
  signal: AbortSignal,
) => Promise<ImageRead | null>;

/**
 * Reads the hub's small preview of an image that a storage node keeps, or
 * `null` where the hub gives none.
 */
export type ReadPreview = (
  image: PostImage & { readonly shownBy: NonNullable<PostImage["shownBy"]> },
  signal: AbortSignal,
) => Promise<DecodedImage | null>;

/** How long a storage node has for an image before the store asks the hub for its preview. */
export const PREVIEW_AFTER_MS = 1000;

/**
 * How many downloads one provider serves at once. Most images of a feed lie
 * at the hub's own storage, so one at a time would make each wait for the
 * one before it; two keep that line moving while one provider that is slow,
 * by fault or by intent, holds only its own images back.
 */
export const DOWNLOADS_PER_PROVIDER = 2;

/**
 * How many downloads run at once in all. A screen 360 pt wide shows one or
 * two photos, and a post either side of them is near enough to fetch, with
 * the neighbours of a set's image, so about four to six images are wanted
 * at a time. Six at once keeps a phone's connection from being split many
 * ways, so the first photo is not the last to finish.
 */
export const DOWNLOADS_AT_ONCE = 6;

/**
 * After this many failures of a storage node in a row the store sends it
 * nothing for `NODE_PAUSE_MS`. Its operator can point its name at a victim
 * (decision 0005, "Viewers' requests to third parties"): with
 * `DOWNLOADS_PER_PROVIDER` downloads at a time, one reader makes at most 4
 * attempts before the pause. The hub's own storage takes no pause.
 */
const NODE_FAILURES = 3;
export const NODE_PAUSE_MS = 10 * 60 * 1000;

/**
 * The encoded bytes the store keeps of images no screen shows, so scrolling
 * back a few posts shows them again without another request: 32 MiB, about
 * eight photos of 4 MiB or sixty of 512 KiB. Images on screen are never
 * dropped, whatever their size; the least recently shown are dropped first.
 * What the platform holds decoded is not counted: it decides itself when it
 * keeps a decoded copy (README, "Known gaps").
 */
export const IMAGE_BUDGET_BYTES = 32 * 1024 * 1024;

/**
 * Which entry an image belongs to: its author and what they signed of it,
 * not its content id alone. A post that names someone else's content id with its
 * own type, size or providers shares nothing with the post it copies,
 * neither a failure nor an image decoded under the other post's type. Two
 * posts of one author share nothing either: the hub's relay may give out
 * the image of the one and not of the other. One that was taken down since it
 * loaded is another entry, which says so.
 */
function keyOf(image: PostImage): string {
  const { account, original, mediaType, size, locations, shownBy, removed } = image;
  const signed = [account, original, mediaType, size, locations];
  return JSON.stringify([...signed, shownBy?.id ?? null, removed === true]);
}

type Entry = {
  readonly key: string;
  readonly image: PostImage;
  state: ImageState;
  /** How many places on screen show it now. */
  watchers: number;
  /** The download, while one runs. */
  stop: AbortController | undefined;
  decoded: DecodedImage | undefined;
  /** The storage node its last download met, if any, and whether it could ask that node itself. */
  node: { readonly provider: string; readonly direct: boolean } | undefined;
  /** The hub's preview while the image itself is not there, and the end of the wait or the request for it. */
  preview: { decoded?: DecodedImage; readonly stop: AbortController } | undefined;
  /** When it last left the screen, by the store's own counter. */
  left: number;
};

const WAITING: ImageState = Object.freeze({ kind: "waiting" });
const LOADING: ImageState = Object.freeze({ kind: "loading" });
const AWAY: ImageState = Object.freeze({ kind: "failed", failure: "away", retry: false });

/**
 * Downloads an image only while a screen shows it or is about to (`want`),
 * at most `DOWNLOADS_PER_PROVIDER` at a time from one provider and
 * `DOWNLOADS_AT_ONCE` in all, and stops a download whose image left every
 * screen. It keeps what it decoded within `IMAGE_BUDGET_BYTES`
 * and releases an image only when no screen shows it, so an address is
 * never revoked under a drawn image. `end` releases everything, for a
 * sign-out. Nothing is kept across a reload: it lives in memory only.
 *
 * It asks no storage node before `nodes` allows it for the image's author:
 * what lies there comes through the hub's relay, or waits for the person's
 * answer where the hub has none and for the photo of a private message. It
 * leaves a node that fails alone for a while (`NODE_PAUSE_MS`). Then the
 * images on screen load again by themselves.
 *
 * While a node is slow, silent or not asked, the hub's preview stands in for
 * its image (`previewOf`). A photo of a private message has none.
 */
export class ImageStore {
  readonly #read: ReadImage;
  /** Gone once the hub said that it has no relay, until a reload. */
  #relay: RelayImage | undefined;
  readonly #preview: ReadPreview | undefined;
  readonly #budget: number;
  readonly #slots: ProviderSlots;
  /** The nodes' own slots: slow ones, however many, leave the hub's storage its `perProvider`. */
  readonly #nodeSlots: ProviderSlots;
  readonly nodes: NodeChoices;
  /** How good what it loads, and what a player plays, is to look. */
  readonly quality: QualityChoice;
  /** The failures in a row of each node. */
  readonly #failures = new Map<string, number>();
  /** The nodes in their pause, each with the function that cancels its end. */
  readonly #away = new Map<string, () => void>();
  readonly #entries = new Map<string, Entry>();
  #clock = 0;
  #ended = false;
  readonly #listeners = new Set<() => void>();

  constructor(
    read: ReadImage,
    {
      budget = IMAGE_BUDGET_BYTES,
      perProvider = DOWNLOADS_PER_PROVIDER,
      atOnce = DOWNLOADS_AT_ONCE,
      nodes = new NodeChoices(),
      quality = new QualityChoice(),
      relay,
      preview,
    }: {
      budget?: number;
      perProvider?: number;
      atOnce?: number;
      nodes?: NodeChoices;
      quality?: QualityChoice;
      relay?: RelayImage;
      preview?: ReadPreview;
    } = {},
  ) {
    this.#read = read;
    this.#relay = relay;
    this.#preview = preview;
    this.#budget = budget;
    this.#slots = new ProviderSlots(perProvider, atOnce);
    this.#nodeSlots = new ProviderSlots(perProvider, atOnce - perProvider);
    this.nodes = nodes;
    this.quality = quality;
    nodes.subscribe(() => {
      for (const entry of this.#entries.values()) {
        const { image, state, node } = entry;
        if (node === undefined || node.direct === nodes.allows(image.account, node.provider)) {
          continue;
        }
        if (state.kind === "asks" || (state.kind === "failed" && (state.retry || state === AWAY))) {
          this.#again(entry);
        }
      }
      this.#notify();
    });
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** The state of `image`. The same object until it changes. */
  stateOf = (image: PostImage): ImageState => this.#entries.get(keyOf(image))?.state ?? WAITING;

  /** The address of the hub's preview of `image`, while a screen shows it and the image itself is not there. */
  previewOf = (image: PostImage): string | null =>
    this.#entries.get(keyOf(image))?.preview?.decoded?.uri ?? null;

  /** The storage node that keeps `image`, once a download met it, or `null`. */
  nodeOf = (image: PostImage): string | null =>
    this.#entries.get(keyOf(image))?.node?.provider ?? null;

  /**
   * How images of `account` at the storage node `provider` load now, or
   * `null` where nothing loads before the person answers, and for the
   * reader's own, which always load directly.
   */
  wayOf(account: string, provider: string): "direct" | "relay" | null {
    if (this.nodes.isOwn(account)) return null;
    if (this.nodes.allows(account, provider)) return "direct";
    return this.#relay === undefined ? null : "relay";
  }

  /** The encoded bytes held for decoded images, on screen or not. */
  get heldBytes(): number {
    let held = 0;
    for (const entry of this.#entries.values()) held += entry.decoded?.bytes ?? 0;
    return held;
  }

  /**
   * Says that a place on screen shows `image`, or is about to. Returns the
   * function that says it no longer does; calling it twice counts once.
   */
  want(image: PostImage): () => void {
    if (this.#ended) return () => undefined;
    const key = keyOf(image);
    let entry = this.#entries.get(key);
    if (entry === undefined) {
      entry = {
        key,
        image,
        state: WAITING,
        watchers: 0,
        stop: undefined,
        decoded: undefined,
        node: undefined,
        preview: undefined,
        left: 0,
      };
      this.#entries.set(key, entry);
    }
    const wanted = entry;
    wanted.watchers += 1;
    if (wanted.state.kind === "waiting") void this.#load(wanted);
    else void this.#wantPreview(wanted);
    let done = false;
    return () => {
      if (done) return;
      done = true;
      this.#unwant(wanted);
    };
  }

  /**
   * What `image` holds once it is there, the way it comes to a screen, or `null`
   * where it does not come, also because its node waits for the person's yes.
   */
  async load(
    image: PostImage,
  ): Promise<{ bytes: Uint8Array; width: number; height: number } | null> {
    const done = this.want(image);
    // A form that asks again gets another try, as a press on "Try again" does.
    this.retry(image);
    try {
      const settled = () =>
        this.#ended || !["waiting", "loading"].includes(this.stateOf(image).kind);
      await new Promise<void>((resolve) => {
        const look = () => {
          if (!settled()) return;
          stop();
          resolve();
        };
        const stop = this.subscribe(look);
        look();
      });
      const decoded = this.#entries.get(keyOf(image))?.decoded;
      const read = await decoded?.read?.().catch(() => null);
      if (decoded === undefined || !read) return null;
      return { bytes: new Uint8Array(read), width: decoded.width, height: decoded.height };
    } finally {
      done();
    }
  }

  /** Fetches an image again after a failure that another try can change. */
  retry(image: PostImage): void {
    const entry = this.#entries.get(keyOf(image));
    if (entry === undefined || entry.state.kind !== "failed" || !entry.state.retry) return;
    this.#again(entry);
  }

  #again(entry: Entry): void {
    this.#set(entry, WAITING);
    if (entry.watchers > 0) void this.#load(entry);
  }

  /**
   * Stops every download and releases every image, for a sign-out or a
   * deleted account. Later calls change nothing.
   */
  end(): void {
    if (this.#ended) return;
    this.#ended = true;
    for (const entry of this.#entries.values()) {
      entry.stop?.abort();
      entry.decoded?.release();
      dropPreview(entry);
    }
    this.#entries.clear();
    for (const cancel of this.#away.values()) cancel();
    this.#away.clear();
    this.#notify();
  }

  /**
   * The way of a video or a recording of `account`. The answers, the pause
   * and the slots of nodes are those of the images. At the hub's own storage
   * it waits for no image: a player loads one part at a time. `refused` hears
   * what to show if nothing plays, with `relayed` once the relay failed.
   */
  recordingWay(
    account: string,
    refused: (state: ImageState, relayed?: true) => void,
  ): RecordingWay {
    const gate = this.#gate(account, refused);
    return {
      gate: async (provider, node, signal) =>
        node ? gate(provider, node, signal) : () => undefined,
      isRelayed: (provider) => this.wayOf(account, provider) === "relay",
      notRelayed: (provider) => refused({ kind: "asks", provider }, true),
      relayIsOff: () => {
        this.#relay = undefined;
        this.#notify();
      },
    };
  }

  /** The gate of one read for `account`. `refused` hears what to show when it may not ask a node. */
  #gate(account: string, refused: (state: ImageState) => void): ImageGate {
    const refuses = (provider: string, node: boolean): boolean => {
      if (!node) return false;
      const allowed = this.nodes.allows(account, provider);
      if (allowed && !this.#away.has(provider)) return false;
      refused(allowed ? AWAY : { kind: "asks", provider });
      return true;
    };
    return async (provider, node, signal) => {
      if (refuses(provider, node)) return null;
      const slots = node ? this.#nodeSlots : this.#slots;
      const giveBack = await slots.gate(provider, signal);
      // The yes was taken back, or the node failed, while this one waited.
      if (refuses(provider, node)) {
        giveBack();
        return null;
      }
      return (heard) => {
        if (node) this.#heard(provider, heard);
        giveBack();
      };
    };
  }

  /** Counts how a node did, and starts its pause after `NODE_FAILURES` failures in a row. */
  #heard(provider: string, heard: ProviderHeard): void {
    if (this.#ended || heard === "stopped" || this.#away.has(provider)) return;
    const failures = heard === "failed" ? (this.#failures.get(provider) ?? 0) + 1 : 0;
    this.#failures.set(provider, failures);
    if (failures < NODE_FAILURES) return;
    this.#failures.delete(provider);
    const timer = setTimeout(() => {
      this.#away.delete(provider);
      for (const entry of this.#entries.values()) {
        if (entry.state === AWAY && entry.image.locations.includes(provider)) this.#again(entry);
      }
    }, NODE_PAUSE_MS);
    this.#away.set(provider, () => clearTimeout(timer));
    // Those that failed before say the same as those that wait, and load again with them.
    for (const entry of this.#entries.values()) {
      const { image, state } = entry;
      if (state.kind === "failed" && this.#isAway(image, state.failure)) this.#set(entry, AWAY);
    }
  }

  /** Whether `image` failed for want of an answer, and a node of it is in its pause now. */
  #isAway({ locations }: PostImage, failure: ImageFailure): boolean {
    return failure === "unreachable" && locations.some((provider) => this.#away.has(provider));
  }

  /** Reads `image` through the hub's relay, in a slot of its node, or `null` where no relay gives it out. */
  async #relayed(
    image: PostImage,
    provider: string,
    signal: AbortSignal,
  ): Promise<ImageRead | null> {
    const { shownBy } = image;
    if (this.#relay === undefined || shownBy === null) return null;
    const giveBack = await this.#nodeSlots.gate(provider, signal);
    try {
      const read = (await this.#relay?.({ ...image, shownBy }, provider, signal)) ?? null;
      if (read === null) this.#relay = undefined;
      return read;
    } finally {
      giveBack();
    }
  }

  #unwant(entry: Entry): void {
    if (this.#ended || this.#entries.get(entry.key) !== entry) return;
    entry.watchers -= 1;
    if (entry.watchers > 0) return;
    // The download stops at once, and gives its provider's slot back; its
    // answer sets the state back to waiting.
    entry.stop?.abort();
    const drawn = entry.preview?.decoded !== undefined;
    dropPreview(entry);
    if (drawn) this.#notify();
    this.#clock += 1;
    entry.left = this.#clock;
    this.#trim();
  }

  async #load(entry: Entry): Promise<void> {
    const stop = new AbortController();
    entry.stop = stop;
    this.#set(entry, LOADING);
    let result: ImageRead;
    let refused: ImageState | undefined;
    const { image } = entry;
    const asked = this.#gate(image.account, (state) => {
      refused = state;
    });
    const gate: ImageGate = async (provider, node, signal) => {
      const met = () => {
        if (node) entry.node = { provider, direct: this.nodes.allows(image.account, provider) };
      };
      met();
      void this.#wantPreview(entry);
      const leave = await asked(provider, node, signal);
      met();
      return leave;
    };
    try {
      result = await this.#read(image, stop.signal, gate);
      const { node } = entry;
      if (result.kind === "failed" && node?.direct === false) {
        const relayed = await this.#relayed(image, node.provider, stop.signal);
        if (relayed !== null) {
          result = relayed;
          refused = undefined;
        }
      }
    } catch {
      result = { kind: "failed", failure: "unreachable" };
    } finally {
      entry.stop = undefined;
    }
    if (this.#ended || this.#entries.get(entry.key) !== entry) {
      if (result.kind === "shown") result.image.release();
      return;
    }
    switch (result.kind) {
      case "shown": {
        const { uri, width, height } = result.image;
        entry.decoded = result.image;
        this.#set(entry, { kind: "shown", uri, width, height, hintsFit: result.hintsFit });
        break;
      }
      case "failed":
        this.#set(
          entry,
          refused ??
            (this.#isAway(entry.image, result.failure)
              ? AWAY
              : { kind: "failed", failure: result.failure, retry: canRetry(result.failure) }),
        );
        break;
      case "aborted":
        this.#set(entry, WAITING);
        // Wanted again while its download stopped: it starts again.
        if (entry.watchers > 0) void this.#load(entry);
        break;
    }
    this.#trim();
  }

  /**
   * Asks the hub once for the preview of what a node keeps, after
   * `PREVIEW_AFTER_MS`, unless the image is there first or leaves the screen.
   */
  async #wantPreview(entry: Entry): Promise<void> {
    const image = entry.image.whole ?? entry.image;
    const { shownBy } = image;
    if (this.#preview === undefined || shownBy === null) return;
    if (entry.node === undefined || entry.preview !== undefined || entry.watchers === 0) return;
    if (entry.state.kind === "shown") return;
    const wanted: NonNullable<Entry["preview"]> = { stop: new AbortController() };
    entry.preview = wanted;
    const { signal } = wanted.stop;
    await new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, PREVIEW_AFTER_MS);
      signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
    });
    const decoded = await this.#preview({ ...image, shownBy }, signal).catch(() => null);
    if (signal.aborted) decoded?.release();
    else if (decoded !== null) {
      wanted.decoded = decoded;
      this.#notify();
    }
  }

  /**
   * Drops the images that left the screen longest ago, until what the store
   * holds fits the budget. An image on screen is never dropped.
   */
  #trim(): void {
    let held = this.heldBytes;
    if (held <= this.#budget) return;
    const idle = [...this.#entries.values()]
      .filter((entry) => entry.watchers === 0 && entry.decoded !== undefined)
      .sort((a, b) => a.left - b.left);
    for (const entry of idle) {
      if (held <= this.#budget) break;
      held -= entry.decoded?.bytes ?? 0;
      entry.decoded?.release();
      this.#entries.delete(entry.key);
    }
    this.#notify();
  }

  #set(entry: Entry, state: ImageState): void {
    entry.state = state;
    if (state.kind === "shown") dropPreview(entry);
    this.#notify();
  }

  #notify(): void {
    for (const listener of this.#listeners) listener();
  }
}

/** Stops the wait or the request for a preview, and releases what came. */
function dropPreview(entry: Entry): void {
  entry.preview?.stop.abort();
  entry.preview?.decoded?.release();
  entry.preview = undefined;
}

type Waiter = { readonly provider: string; readonly grant: () => void };

/**
 * The downloads that may run: at most `perProvider` from one provider and
 * `atOnce` in all. A download waits at `gate` before it asks a provider;
 * the first to wait whose provider has room goes first, so a provider at
 * its limit holds back only its own.
 */
class ProviderSlots {
  readonly #perProvider: number;
  readonly #atOnce: number;
  readonly #running = new Map<string, number>();
  #total = 0;
  #waiting: Waiter[] = [];

  constructor(perProvider: number, atOnce: number) {
    this.#perProvider = perProvider;
    this.#atOnce = atOnce;
  }

  readonly gate = (provider: string, signal?: AbortSignal): Promise<() => void> =>
    new Promise((resolve) => {
      if (signal?.aborted === true) {
        resolve(() => undefined);
        return;
      }
      const waiter: Waiter = {
        provider,
        grant: () => {
          signal?.removeEventListener("abort", leave);
          resolve(this.#take(provider));
        },
      };
      // Left the screen while it waited: its place in line goes.
      const leave = () => {
        this.#waiting = this.#waiting.filter((other) => other !== waiter);
        resolve(() => undefined);
      };
      signal?.addEventListener("abort", leave, { once: true });
      this.#waiting.push(waiter);
      this.#next();
    });

  #take(provider: string): () => void {
    this.#total += 1;
    this.#running.set(provider, (this.#running.get(provider) ?? 0) + 1);
    let given = false;
    return () => {
      if (given) return;
      given = true;
      this.#total -= 1;
      const left = (this.#running.get(provider) ?? 1) - 1;
      if (left === 0) this.#running.delete(provider);
      else this.#running.set(provider, left);
      this.#next();
    };
  }

  #next(): void {
    for (const waiter of [...this.#waiting]) {
      if (this.#total >= this.#atOnce) return;
      if ((this.#running.get(waiter.provider) ?? 0) >= this.#perProvider) continue;
      this.#waiting = this.#waiting.filter((other) => other !== waiter);
      waiter.grant();
    }
  }
}
