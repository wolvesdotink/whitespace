// What this device knows of the email address of the account. What the root key
// signed since is news: with it the way back into the account can lead
// somewhere else. What this device sent itself is none.
//
// The address itself is not kept: a blocked device may not read it, since it
// names the mailbox to break into next.

import type { AccountApi, Outcome } from "../session/controller";
import { type DeviceValue, storedValue } from "../session/deviceValue";
import type { KeyValue } from "../stories/opened";
import type { EmailState, SignedChange } from "./email";

type Use = "notices" | "way-back";
type Address = { readonly text: string; readonly use: Use };

export type KnownAddress = {
  /** `id` is a hash of the address, so it says only whether another one is the same. */
  readonly address: { readonly id: string; readonly use: Use } | null;
  /** The hub's word that this is what the account's key signed last (`DeviceList.emailMark`). */
  readonly mark: string | null;
};

const NOTHING: KnownAddress = { address: null, mark: null };
/** The storage's key, and before each address that is hashed for it. */
const KEY = "whitespace.knownAddress";

export function storedAddress(storage: KeyValue | undefined): DeviceValue<KnownAddress> {
  return storedValue<KnownAddress>(storage, KEY, (value) => {
    if (typeof value !== "object" || value === null) return null;
    if (!("mark" in value && "address" in value)) return null;
    const { mark, address } = value;
    if (mark !== null && typeof mark !== "string") return null;
    if (address === null) return { address, mark };
    if (typeof address !== "object" || !("id" in address && "use" in address)) return null;
    const { id, use } = address;
    if (typeof id !== "string" || (use !== "notices" && use !== "way-back")) return null;
    return { address: { id, use }, mark };
  });
}

export type AddressNews = (
  | { readonly how: "came" | "changed" | "on" | "off"; readonly address: Address }
  | { readonly how: "went" }
) & {
  /** The day the hub took it, in days since 1 January 1970, or `null` if it does not say. */
  readonly day: number | null;
};

type Api = Pick<AccountApi, "contentIdOf" | "email" | "knownAddress">;

/** Owns what this device tells the person of the address of the account. */
export class AddressWatch {
  #news: AddressNews | null = null;
  /** What the person knows once they dismiss the news. */
  #next: KnownAddress = NOTHING;
  /** What this device sent. The hub can have it although its answer got lost. */
  #sent: string | null = null;
  /** Kept here too, for a storage that keeps nothing. */
  #here: KnownAddress | null = null;
  /** One call at a time: a look from before a change would tell of it. */
  #turn: Promise<unknown> = Promise.resolve();
  readonly #listeners = new Set<() => void>();
  readonly #api: Api;

  constructor(api: Api) {
    this.#api = api;
  }

  getSnapshot = (): AddressNews | null => this.#news;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /**
   * The hub's list of the devices came with `mark`. The address is read only if
   * that is another one than this device knows, so a hub that keeps none is
   * asked nothing.
   */
  heard = (mark: string | null): Promise<void> =>
    this.#inTurn(async () => {
      const before = this.#known();
      if (mark === (before?.mark ?? null)) {
        // What there is at the first look is no news.
        if (before === null) this.#know(NOTHING);
        return this.#tell(null);
      }
      const read = await this.#api.email.read().catch(() => null);
      if (read?.ok) this.#compare(read.value, mark);
    });

  #compare(state: EmailState | null, mark: string | null): void {
    // The person can have dismissed something meanwhile.
    const known = this.#known();
    const address = state?.address ?? null;
    if (state === null || !state.fits || address?.use === null) {
      // No key signed for it, so it tells nothing. The page of the address does.
      const first = address && { text: address.text, use: "notices" as const };
      const before = known === null ? this.#kept(first) : known.address;
      // A hub that can read no address now is asked again once it can.
      this.#know({ address: before, mark: state === null ? null : mark });
      this.#tell(null);
      return;
    }
    const now = address && { text: address.text, use: address.use };
    const isOwn = this.#sent !== null && this.#sent === state.consent;
    const how = known === null || isOwn ? null : this.#changed(known, now);
    this.#next = { address: this.#kept(now), mark };
    if (how === null) this.#know(this.#next);
    const day = state.consentedOn;
    if (how === null || how === "went") this.#tell(how && { how, day });
    else if (now !== null) this.#tell({ how, address: now, day });
  }

  /** What happened to the address since `known`, or `null` if nothing did. */
  #changed(known: KnownAddress, now: Address | null): AddressNews["how"] | null {
    const before = known.address;
    if (now === null) return before === null ? null : "went";
    if (before === null) return "came";
    if (before.id !== this.#kept(now)?.id) return "changed";
    if (before.use === now.use) return null;
    return now.use === "way-back" ? "on" : "off";
  }

  /** What this device keeps of `address`. */
  #kept(address: Address | null): KnownAddress["address"] {
    if (address === null) return null;
    const { text, use } = address;
    return { id: this.#api.contentIdOf(new TextEncoder().encode(`${KEY}\n${text}`)), use };
  }

  /** Sends what the account's key signed, which is then no news here. */
  send = (signed: SignedChange, code: string | null): Promise<Outcome<null>> =>
    this.#inTurn(async () => {
      this.#sent = signed.consent;
      const answer = await this.#api.email.send(signed, code);
      if (answer.ok) {
        const says = signed.address;
        const now =
          says && ({ text: says.text, use: says.wayBack ? "way-back" : "notices" } as const);
        this.#know({ address: this.#kept(now), mark: this.#known()?.mark ?? null });
        this.#tell(null);
      }
      return answer;
    });

  dismiss = (): void => {
    this.#know(this.#next);
    this.#tell(null);
  };

  #known(): KnownAddress | null {
    return this.#api.knownAddress().read() ?? this.#here;
  }

  #know(known: KnownAddress): void {
    this.#api.knownAddress().write(known);
    this.#here = known;
  }

  #tell(news: AddressNews | null): void {
    if (news === this.#news) return;
    this.#news = news;
    for (const listener of this.#listeners) listener();
  }

  #inTurn<T>(run: () => Promise<T>): Promise<T> {
    const result = this.#turn.then(run);
    this.#turn = result.catch(() => {});
    return result;
  }
}
