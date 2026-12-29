// The keys of organisations on this device: how an owner makes them, how a
// device gets them, and how it passes them on (identity protocol, sections
// 20.2 to 20.6). And which root key counts for the organisations that the
// person follows or belongs to (directory protocol, section 8.7).

import { type ApiClient, type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type Clock,
  type OrganisationKey,
  type Session,
  systemClock,
  type UnixSeconds,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import {
  addCertificates,
  checkWithPins,
  pinAccounts,
  pinAgreed,
  pinOrganisation,
  type ServedRootKey,
} from "./directory.ts";
import { CryptoError } from "./errors.ts";
import { hubTime, type Voice } from "./publish.ts";
import type { SecretStore } from "./store.ts";

/** `voice` signs what an organisation publishes. `root` says which voice key counts. */
export type KeyKind = components["schemas"]["SharedKeyKind"];

/** What this device has of an organisation's keys. */
export interface HeldKeys {
  readonly held: readonly KeyKind[];
  /** The keys that came and did not open. The owners and admins can share them again. */
  readonly damaged: readonly KeyKind[];
  /** Whether this device made keys and does not know whether the hub took them: `setUp` goes on. */
  readonly unfinished: boolean;
  /** Whether a new voice key is on its way into the place of the old one: `replace` goes on. */
  readonly replacing: boolean;
  /**
   * The root key that took the place of a lost one, by the code that the person
   * compares with the organisation's website before `agree`, whether they said
   * no to it, and when it was made as its maker says, in seconds since the Unix
   * epoch. `null` while there is nothing to ask.
   */
  readonly asked: {
    readonly code: string;
    readonly declined: boolean;
    readonly replacedAt: number;
  } | null;
  /** Whether this device made the next root key: `nextCode` shows its code, `changeRootKey` uses it. */
  readonly changing: boolean;
}

/** Answers a viewer state that is in use beside `OrganisationKeys`, while there is one. */
export type ViewerInUse = () => ViewerState | undefined;

/** Why this device keeps the root key of an organisation: the person follows it, or belongs to it. */
export type KeepsFor = "follow" | "member";

/** A device to which a key can go. */
export interface KeyDevice {
  readonly account: string;
  /** The key id of the device, 64 hex digits. */
  readonly id: string;
  /** When the hub recorded the device, in seconds since the Unix epoch. */
  readonly addedAt: number;
  /** What the hub keeps for it. Only an owner reads of `root`. */
  readonly holds: readonly KeyKind[];
  readonly receivingKey: string;
}

/** A member whose devices can get a key. */
export interface KeyMember {
  readonly account: string;
  /** Only the devices of an owner can get the root key. */
  readonly owner: boolean;
  /** What the person reads on their own devices (`compareCode`), or `null` if the hub showed no valid root key. */
  readonly code: string | null;
  /**
   * What the person here confirmed about the member with this code: `voice`
   * that it is them, `root` also that they are an owner. Or they confirmed
   * another code, or nothing. The own account is confirmed for both.
   */
  readonly confirmed: KeyKind | "other_code" | "no";
  /**
   * The date of the member's way back by mail, which gave them another code,
   * while readers have to be told of it, or `null`. Say it before the person
   * lets them in.
   */
  readonly cameBackAt: UnixSeconds | null;
  readonly devices: readonly KeyDevice[];
}

export interface OrganisationKeysOptions {
  readonly crypto: WhitespaceCrypto;
  readonly store: SecretStore;
  /** Makes a client that signs with a session: the device's own, or that of a voice key. */
  readonly clientOf: (session: Session) => ApiClient;
  readonly session: Session;
  /** The hub's root key, encoded. */
  readonly hubRootKey: Uint8Array;
  /** Makes a viewer state that has pinned the root key of the own account. */
  readonly viewer: () => Promise<ViewerState>;
  readonly clock?: Clock;
}

interface KeptKey {
  /** The encoded verifying key, base64url. */
  readonly key: string;
  /** The key itself, sealed to this device as a share. */
  readonly share: string;
}

interface Confirmed {
  readonly code: string;
  /** The key for which the person confirmed the account. `root` covers both. */
  readonly kind: KeyKind;
}

/** The last time a root key took the place of a lost one. */
export interface ReplacedKey {
  /** The code of the root key that the directory shows now. */
  readonly code: string;
  /** In seconds since the Unix epoch, as whoever made the replacement says. */
  readonly at: number;
}

/** The root key that the directory shows now, and the last change that led to it. */
interface Shown {
  readonly answer: ServedRootKey;
  readonly rootKey: Uint8Array;
  readonly last: Uint8Array | null;
}

interface Kept {
  readonly keys: Partial<Readonly<Record<KeyKind, KeptKey>>>;
  /** The root key that counts for this device since it first asked, base64url. */
  readonly rootKey: string | null;
  /** The one that somebody has to be asked about, and whether they said no. */
  readonly asked?: {
    readonly rootKey: string;
    readonly declined: boolean;
    readonly replacedAt: number;
  };
  /** The root key that this device made to take over. */
  readonly next?: KeptKey;
  readonly keptFor?: readonly KeepsFor[];
  readonly damaged: readonly KeyKind[];
  readonly unfinished: boolean;
  /** The next voice key, and the key id of the one whose place it takes. */
  readonly replacing?: { readonly next: KeptKey; readonly old: string };
  readonly confirmed: Readonly<Record<string, Confirmed>>;
}

/** The value in the store: the keys sealed to the device key `device`. */
interface Stored {
  readonly device: string;
  readonly organisations: Readonly<Record<string, Kept>>;
}

const NOTHING: Kept = {
  keys: {},
  rootKey: null,
  damaged: [],
  unfinished: false,
  confirmed: {},
};

const isRecord = (value: unknown): value is Readonly<Record<string, unknown>> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

function isBase64(text: string): boolean {
  try {
    fromBase64(text);
    return true;
  } catch {
    return false;
  }
}

/** Whether an entry has the parts that every entry has. */
function isWhole(kept: unknown): boolean {
  if (!isRecord(kept)) return false;
  const { keys, confirmed, damaged, rootKey }: Partial<Record<keyof Kept, unknown>> = kept;
  const named = rootKey === null || (typeof rootKey === "string" && isBase64(rootKey));
  return isRecord(keys) && isRecord(confirmed) && Array.isArray(damaged) && named;
}

/** An account id in hex. */
const ACCOUNT = /^[0-9a-f]{32}$/;

/** The certificates of the hub's keys, as `GET /directory/hub-keys` answers them. */
type Certificates = Parameters<typeof addCertificates>[1];

type Answer<T> =
  | { readonly ok: true; readonly data: T }
  | { readonly ok: false; readonly error: ApiError };

function need<T>(answer: Answer<T>): T {
  if (answer.ok) return answer.data;
  throw answer.error;
}

/**
 * The code by which two people compare the root key of an account: six groups
 * of five digits (identity protocol section 20.5).
 */
export function compareCode(crypto: WhitespaceCrypto, rootKey: Uint8Array): string {
  // A content id is a byte for the algorithm and the hash.
  const hash = new DataView(crypto.contentId(rootKey).slice(1).buffer);
  const group = (i: number) => String(hash.getUint32(4 * i) % 100_000).padStart(5, "0");
  return [0, 1, 2, 3, 4, 5].map(group).join(" ");
}

/**
 * The keys of organisations that one device holds. Its store has them sealed
 * to the device key, so they are of no use without it. Each call throws the
 * `ApiError` with which the hub kept it from its end, and can be repeated.
 */
export class OrganisationKeys {
  readonly #options: OrganisationKeysOptions;
  readonly #client: ApiClient;
  readonly #clock: Clock;
  readonly #device: string;

  constructor(options: OrganisationKeysOptions) {
    this.#options = options;
    this.#client = options.clientOf(options.session);
    this.#clock = options.clock ?? systemClock;
    this.#device = toHex(options.session.deviceKeyId);
  }

  /** The code of the own account, for the people who compare it. */
  async ownCode(): Promise<string | null> {
    const { crypto, session } = this.#options;
    const viewer = await this.#options.viewer();
    const rootKey = viewer.pinnedRootKey(session.account);
    viewer.dispose();
    return rootKey === null ? null : compareCode(crypto, rootKey);
  }

  /** What this device holds, without asking the hub. */
  async read(organisation: string): Promise<HeldKeys> {
    const kept = await this.#kept(organisation);
    const asked = kept.asked && {
      code: compareCode(this.#options.crypto, fromBase64(kept.asked.rootKey)),
      declined: kept.asked.declined,
      replacedAt: kept.asked.replacedAt,
    };
    return { ...heldOf(kept), asked: asked ?? null };
  }

  /**
   * The root keys that count for the organisations this device keeps one of, by
   * account id, for a viewer state to begin with.
   */
  async rootKeys(): Promise<ReadonlyMap<string, Uint8Array>> {
    const { organisations } = await this.#stored();
    return new Map(
      Object.entries(organisations).flatMap(([id, { rootKey, unfinished }]) =>
        rootKey === null || unfinished ? [] : [[id, fromBase64(rootKey)] as const],
      ),
    );
  }

  /**
   * Keeps the root key of each of `organisations`, which the person follows or
   * belongs to, in one write, and answers which of them have one. What the hub
   * does not answer for keeps the others from nothing, and then this throws.
   * An id that no organisation can have is left out, such as that of the own
   * account. `viewer` as for `refresh`.
   */
  async keep(
    organisations: readonly string[],
    why: KeepsFor,
    viewer?: ViewerInUse,
  ): Promise<ReadonlySet<string>> {
    const { session } = this.#options;
    const listed = organisations.filter((id) => ACCOUNT.test(id) && id !== session.accountText);
    const able = [...new Set(listed)];
    const before = (await this.#stored()).organisations;
    const missing = able.filter((id) => (before[id]?.rootKey ?? null) === null);
    const found = new Map<string, readonly [ServedRootKey, Uint8Array]>();
    const failures: unknown[] = [];
    let certificates: Certificates = [];
    const find = async (fresh: ViewerState, hubKeys: Certificates) => {
      certificates = hubKeys;
      for (const id of missing) {
        try {
          const answer = await this.#served(id);
          if (answer === null) continue;
          pinOrganisation(fresh, fromHex(id), answer, null, () => true);
          const rootKey = fresh.pinnedRootKey(fromHex(id));
          if (rootKey !== null) found.set(id, [answer, rootKey]);
        } catch (error: unknown) {
          failures.push(error);
          if (!(error instanceof CryptoError)) return;
        }
      }
    };
    if (missing.length > 0) await this.#verifying([], find);
    const after = await this.#changeAll(able, (kept, id) => {
      const { keptFor = [], rootKey, unfinished } = kept;
      const first = rootKey === null && !unfinished ? found.get(id)?.[1] : undefined;
      if (first === undefined && keptFor.includes(why)) return kept;
      return {
        ...kept,
        ...(first && { rootKey: toBase64Url(first) }),
        keptFor: [...new Set([...keptFor, why])],
      };
    });
    for (const [id, [answer, rootKey]] of found) {
      try {
        if (after[id]?.rootKey === toBase64Url(rootKey))
          pinInUse(viewer, certificates, fromHex(id), answer, rootKey);
      } catch (error: unknown) {
        failures.push(error);
      }
    }
    if (failures.length > 0) throw failures[0];
    return new Set(able.filter((id) => (after[id]?.rootKey ?? null) !== null));
  }

  /**
   * Forgets it after the person ended the follow or left, unless the other
   * reason holds. Whoever left loses the keys here too. Never on the hub's word:
   * it could make the device forget which root key counts, and show another.
   * `viewer`, a state that is in use, then goes by the root key that the
   * directory shows, as at first contact.
   */
  async forget(organisation: string, why: KeepsFor, viewer?: ViewerInUse): Promise<void> {
    let had = false;
    const { rootKey: stays } = await this.#change(organisation, (kept) => {
      const { keptFor = [], rootKey, asked } = kept;
      had = rootKey !== null;
      const left = keptFor.filter((reason) => reason !== why);
      if (why === "follow") {
        if (left.length === keptFor.length) return kept;
        return left.length > 0 || Object.keys(kept.keys).length > 0
          ? { ...kept, keptFor: left }
          : null;
      }
      return left.length === 0
        ? null
        : { ...NOTHING, rootKey, ...(asked && { asked }), keptFor: left };
    });
    const id = fromHex(organisation);
    // Of a person it kept nothing, and theirs is never replaced.
    if (!had || stays !== null || !viewer?.()?.pinnedRootKey(id)) return;
    const answer = await this.#served(organisation);
    if (answer === null) return;
    await this.#verifying([], (fresh, certificates) => {
      pinOrganisation(fresh, id, answer, null, () => true);
      pinInUse(viewer, certificates, id, answer, fresh.pinnedRootKey(id));
    });
  }

  /**
   * Asks the directory which root key the organisation has now. One that the
   * old root key signed for counts from here on, and the old one goes. One that
   * took the place of a lost root key waits for the person's answer: until then
   * the old one counts. `viewer`, a state that is in use already, pins the one
   * that counts now.
   */
  async refresh(organisation: string, viewer?: ViewerInUse): Promise<void> {
    await this.#refresh(organisation, null, viewer);
  }

  /**
   * `refresh` for those of `organisations` of which this device keeps a root
   * key. Answers all it keeps one of. A directory answer about one of them that
   * does not follow from its root key keeps the others from nothing.
   */
  async refreshKept(
    organisations: Iterable<string>,
    viewer?: ViewerInUse,
  ): Promise<ReadonlySet<string>> {
    const kept = new Set((await this.rootKeys()).keys());
    for (const id of organisations) {
      if (!kept.has(id)) continue;
      try {
        await this.refresh(id, viewer);
      } catch (error: unknown) {
        if (!(error instanceof CryptoError)) throw error;
      }
    }
    return kept;
  }

  /**
   * `refresh`, for somebody who agreed to `agreed`. Returns the root key that
   * the directory shows, also one that is still asked about, and its last
   * change, if any. `null` while there is none, or a set-up goes on.
   */
  async #refresh(
    organisation: string,
    agreed: string | null,
    using?: ViewerInUse,
  ): Promise<Shown | null> {
    const before = await this.#kept(organisation);
    if (before.unfinished) return null;
    const answer = await this.#served(organisation);
    if (answer === null) return null;
    const id = fromHex(organisation);
    const own = agreed ?? before.next?.key;
    const past = await this.#isPast(id, answer, before.next);
    return this.#verifying([], async (viewer, certificates) => {
      const old = before.rootKey === null ? null : fromBase64(before.rootKey);
      const asked = pinOrganisation(viewer, id, answer, old, (key) => toBase64Url(key) === own);
      const pinned = viewer.pinnedRootKey(id);
      if (pinned === null) throw new CryptoError("wrong_signer");
      const rootKey = toBase64Url(pinned);
      await this.#change(organisation, (stored) => {
        // A set-up began, or another tab was first.
        if (stored.unfinished || stored.rootKey !== before.rootKey) return stored;
        const { next, ...others } = stored;
        const kept: Kept = past && next?.key === before.next?.key ? others : stored;
        if (asked !== null) {
          const { replacedAt } = asked;
          return kept.asked?.rootKey === rootKey
            ? kept
            : { ...kept, asked: { rootKey, declined: false, replacedAt } };
        }
        // A no stays, or a hub could take a root key back and ask about it again.
        if (kept.rootKey === rootKey && kept.asked?.declined !== false) return kept;
        const { asked: _, keys, ...rest } = kept;
        const root = [keys.root, kept.next].find((key) => key?.key === rootKey);
        const { root: _old, ...speaking } = keys;
        return { ...rest, rootKey, keys: { ...speaking, ...(root && { root }) } };
      });
      if (asked === null) pinInUse(using, certificates, id, answer, pinned);
      return { answer, rootKey: pinned, last: viewer.rootKeyChanges(id).at(-1) ?? null };
    });
  }

  /**
   * Whether `next`, the root key made here, counted and does no more: no root
   * key comes back, so a change to it would fail for ever. A state that begins
   * with it as its pin finds it in the chain, or refuses the chain.
   */
  async #isPast(id: Uint8Array, answer: ServedRootKey, next?: KeptKey): Promise<boolean> {
    if (next === undefined) return false;
    return this.#verifying([], (viewer) => {
      try {
        const [key, agreed] = [fromBase64(next.key), () => true];
        pinOrganisation(viewer, id, answer, key, agreed);
        return toBase64Url(viewer.pinnedRootKey(id) ?? key) !== next.key;
      } catch (error: unknown) {
        if (error instanceof CryptoError) return false;
        throw error;
      }
    });
  }

  /** The directory's answer about the root key of `organisation`, or `null` while it has none. */
  async #served(organisation: string): Promise<ServedRootKey | null> {
    const route = "/directory/accounts/{account}/root-key";
    const path = { account: organisation };
    const answer = await this.#client.get(route, { path, cache: "reload" });
    const { error } = answer.ok ? { error: null } : answer;
    return error instanceof ApiProblem && error.status === 404 ? null : need(answer);
  }

  /**
   * The last replacement of a lost root key of `organisation` that the
   * directory shows, for its page, or `null`. Of an organisation this device
   * keeps a root key of it does what `refresh` does first.
   */
  async replaced(organisation: string, viewer?: ViewerInUse): Promise<ReplacedKey | null> {
    const keeps = (await this.#kept(organisation)).rootKey !== null;
    const shown = keeps ? await this.#refresh(organisation, null, viewer) : null;
    const answer = shown?.answer ?? (await this.#served(organisation));
    if (answer === null) return null;
    const id = fromHex(organisation);
    return this.#verifying([], (fresh) => {
      pinOrganisation(fresh, id, answer, null, () => true);
      const [at, rootKey] = [fresh.lostKeyReplacedAt(id), fresh.pinnedRootKey(id)];
      if (at === null || rootKey === null) return null;
      return { code: compareCode(this.#options.crypto, rootKey), at };
    });
  }

  /** The organisations about whose root key the person has to answer. It asks nobody. */
  async open(): Promise<readonly string[]> {
    const { organisations } = await this.#stored();
    return Object.entries(organisations).flatMap(([id, { asked }]) =>
      asked?.declined === false ? [id] : [],
    );
  }

  /**
   * The person compared `code` with the organisation's website, and the root
   * key with that code counts from now on. `false` says that the hub names
   * another one meanwhile, about which `read` asks then. `viewer` as for `refresh`.
   */
  async agree(organisation: string, code: string, viewer?: ViewerInUse): Promise<boolean> {
    const { asked } = await this.#kept(organisation);
    const { crypto } = this.#options;
    if (asked === undefined || compareCode(crypto, fromBase64(asked.rootKey)) !== code)
      return false;
    await this.#refresh(organisation, asked.rootKey, viewer);
    return (await this.#kept(organisation)).rootKey === asked.rootKey;
  }

  /** The person said no: `read` says so until another root key comes. */
  async decline(organisation: string): Promise<void> {
    await this.#change(organisation, (kept) =>
      kept.asked === undefined ? kept : { ...kept, asked: { ...kept.asked, declined: true } },
    );
  }

  /**
   * The code of the root key that takes over with `changeRootKey`. The first
   * call makes the key, and the device keeps it until the change is through, so
   * the organisation's website can show the code meanwhile.
   */
  async nextCode(organisation: string): Promise<string> {
    const { crypto } = this.#options;
    const { next } = await this.#change(organisation, (kept) =>
      kept.next === undefined
        ? {
            ...kept,
            next: this.#sealed(crypto.generateOrganisationRootKey(fromHex(organisation))),
          }
        : kept,
    );
    if (next === undefined) throw new CryptoError("unexpected");
    return compareCode(crypto, fromBase64(next.key));
  }

  /**
   * Gives the organisation the root key with the `code` of `nextCode`, for one
   * of its owners: `planned` with the old root key, which this device holds, or
   * `lost` without it, once the website shows the code. It holds at once, and
   * nobody but this device has the new key yet. A call that breaks off goes on
   * when it is repeated, and one whose key counts already changes nothing.
   * `other_owner` says that this device does not hold the root key that counts
   * now, because another owner changed it: only `lost` helps then. `asked` says
   * that `read` asks about a replacement first. After a no `lost` takes its place.
   */
  async changeRootKey(
    organisation: string,
    how: "planned" | "lost",
    code: string,
    viewer?: ViewerInUse,
  ): Promise<"done" | "other_owner" | "asked"> {
    const shown = await this.#refresh(organisation, null, viewer);
    const kept = await this.#kept(organisation);
    const has = (key: string | null | undefined) =>
      key != null && compareCode(this.#options.crypto, fromBase64(key)) === code;
    // Whether a replacement is the owners' own, the person says first. After a
    // no, only another replacement takes its place.
    if (kept.asked?.declined === false) return "asked";
    if (!has(kept.next?.key))
      return kept.asked === undefined && has(kept.rootKey) ? "done" : "other_owner";
    if (kept.next === undefined || shown === null) throw new CryptoError("invalid_input");
    if (kept.rootKey !== kept.next.key) {
      if (how === "planned" && (kept.asked !== undefined || kept.keys.root === undefined))
        return "other_owner";
      await this.#sendChange(organisation, how, kept, shown);
      await this.#refresh(organisation, null, viewer);
    }
    if (!(await this.#finishChange(organisation))) throw new CryptoError("unexpected");
    return "done";
  }

  /** Tells the hub that this device holds the next root key, once that one counts. */
  async #finishChange(organisation: string): Promise<boolean> {
    const { rootKey, next } = await this.#kept(organisation);
    if (next === undefined || next.key !== rootKey) return false;
    // This can be the first thing the device does for an organisation.
    await this.#nameReceivingKey();
    const own = { path: { device: this.#device }, body: { share: next.share } };
    need(await this.#client.put("/identity/key-shares/{device}", own));
    await this.#change(organisation, ({ next: _, ...rest }) => rest);
    return true;
  }

  async #sendChange(
    organisation: string,
    how: "planned" | "lost",
    { keys, next }: Kept,
    shown: Shown,
  ): Promise<void> {
    const { key_id, open_keys } = await this.#currentVoiceKey(organisation);
    const opened = [this.#open(organisation, next)];
    if (how === "planned") opened.push(this.#open(organisation, keys.root));
    const [newRootKey, oldRootKey] = opened.map((key) => key.rootKey());
    try {
      if (newRootKey === undefined) throw new CryptoError("unexpected");
      const input = {
        account: fromHex(organisation),
        hubRootKey: this.#options.hubRootKey,
        previous: shown.last,
        // The current voice key goes on alone, and no other is left out (section 20.6).
        keep: [fromHex(key_id)],
        end: open_keys.filter((id) => id !== key_id).map(fromHex),
        signedAt: this.#clock(),
      };
      const change =
        oldRootKey === undefined
          ? newRootKey.replaceLost({ ...input, oldRootKey: shown.rootKey })
          : oldRootKey.change({ ...input, newRootKey });
      const path = { id: organisation };
      const body = { change: toBase64Url(change) };
      need(await this.#client.post("/organisations/{id}/root-key-changes", { path, body }));
    } finally {
      for (const key of [newRootKey, oldRootKey, ...opened]) key?.dispose();
    }
  }

  /**
   * Whether this device holds the root key of `organisation`, or without one
   * that of any, without asking the hub.
   */
  async holdsRootKey(organisation?: string): Promise<boolean> {
    const { organisations } = await this.#stored();
    return Object.entries(organisations).some(
      ([id, { keys }]) => keys.root !== undefined && (organisation ?? id) === id,
    );
  }

  /**
   * Makes the keys of an organisation that has none, for one of its owners.
   * The device stores them before it asks the hub, and a later call goes on
   * with the same ones, so a call that breaks off makes no second identity.
   * `other_owner` says that another owner was first: the keys made here are
   * gone, and what this device got from others stays.
   */
  async setUp(organisation: string): Promise<"done" | "other_owner"> {
    const { crypto } = this.#options;
    const id = fromHex(organisation);
    const { keys, unfinished } = await this.#change(organisation, (kept) => {
      if (kept.rootKey !== null) return kept;
      const root = this.#sealed(crypto.generateOrganisationRootKey(id));
      const voice = this.#sealed(crypto.generateVoiceKey(id));
      return { ...kept, keys: { root, voice }, rootKey: root.key, unfinished: true };
    });
    if (!unfinished) return keys.root === undefined ? "other_owner" : "done";
    let settled: "done" | "other_owner" | null = null;
    try {
      await this.#enrol(organisation, keys.root, keys.voice, null);
    } catch (error: unknown) {
      if (error instanceof ApiProblem) settled = await this.#settle(organisation);
      if (settled === null) throw error;
    }
    return settled ?? (await this.#settle(organisation)) ?? "done";
  }

  /**
   * Has the hub approve and take `voiceKept`, certified by the root key: as the
   * first voice key, or in the place of the one with the key id `replaces`.
   */
  async #enrol(
    organisation: string,
    rootKept: KeptKey | undefined,
    voiceKept: KeptKey | undefined,
    replaces: string | null,
  ): Promise<void> {
    const { session, clientOf } = this.#options;
    const id = fromHex(organisation);
    const handles: { dispose(): void }[] = [];
    const held = <T extends { dispose(): void }>(handle: T): T => {
      handles.push(handle);
      return handle;
    };
    try {
      const root = held(this.#open(organisation, rootKept));
      const voice = held(this.#open(organisation, voiceKept));
      const rootKey = held(root.rootKey());
      const speaker = held(voice.session(session));
      const now = this.#clock();
      const place = replaces === null ? { root_key: toBase64Url(root.verifyingKey) } : { replaces };
      need(
        await this.#client.put("/organisations/{id}/voice-key/approval", {
          path: { id: organisation },
          body: { key_id: toHex(voice.keyId), ...place },
        }),
      );
      const certificate = rootKey.certifyDevice(id, voice.verifyingKey, now);
      const body = speaker.addDeviceBody(certificate, root.verifyingKey, now);
      const path = { account: organisation };
      need(
        await clientOf(speaker).post("/identity/accounts/{account}/certificates", { path, body }),
      );
    } finally {
      for (const handle of handles.reverse()) handle.dispose();
    }
  }

  /**
   * Since which day the voice key should be replaced, as the hub knows it, in
   * seconds since the Unix epoch, or `null`. Only an owner may ask.
   */
  async dueSince(organisation: string): Promise<number | null> {
    return (await this.#currentVoiceKey(organisation)).replace_since ?? null;
  }

  async #currentVoiceKey(organisation: string) {
    const query = { organisation };
    return need(await this.#client.get("/identity/voice-key", { query }));
  }

  /**
   * Puts a new voice key in the place of the current one, for an owner whose
   * device holds the root key, and shares it with this device and with those of
   * everybody whom the person confirmed here. The old key ends last, so one
   * always works. A call that breaks off goes on with the same key when it is
   * repeated. `other_owner` says that another owner replaced the key meanwhile.
   */
  async replace(organisation: string): Promise<"done" | "other_owner"> {
    const { crypto } = this.#options;
    const id = fromHex(organisation);
    const { key_id: current } = await this.#currentVoiceKey(organisation);
    const { keys, replacing } = await this.#change(organisation, (kept) => {
      if (kept.keys.root === undefined || kept.replacing !== undefined) return kept;
      const next = this.#sealed(crypto.generateVoiceKey(id));
      return { ...kept, replacing: { next, old: current } };
    });
    if (replacing === undefined) throw new CryptoError("invalid_input");
    const { next, old } = replacing;
    const finish = () => this.#change(organisation, ({ replacing: _, ...kept }) => kept);
    if (current !== this.#idOf(next.key)) {
      if (current !== old) {
        await finish();
        return "other_owner";
      }
      await this.#enrol(organisation, keys.root, next, old);
    }
    // Before the device takes the key: an answer without its share would end it.
    const own = { path: { device: this.#device }, body: { share: next.share } };
    need(await this.#client.put("/identity/key-shares/{device}", own));
    await this.#change(organisation, (kept) => ({ ...kept, keys: { ...kept.keys, voice: next } }));
    const others = (await this.members(organisation))
      .filter(({ confirmed }) => confirmed === "voice" || confirmed === "root")
      .flatMap(({ devices }) => devices)
      .filter((device) => device.id !== this.#device);
    await this.share(organisation, "voice", others);
    const root = this.#open(organisation, keys.root);
    const rootKey = root.rootKey();
    const { body } = rootKey.revokeDevice(id, fromHex(old), this.#clock());
    for (const handle of [rootKey, root]) handle.dispose();
    const revocations = "/organisations/{id}/voice-key/revocations";
    need(await this.#client.post(revocations, { path: { id: organisation }, body }));
    await finish();
    return "done";
  }

  /**
   * Asks the directory whose root key the hub took after a set-up here: that
   * of this device, also if the answer was lost, or that of an owner who was
   * first. The hub then also keeps the shares of this device, or the keys made
   * here go. A hub that lies about that can cost this set-up, on which no
   * reader relies yet. `null` while the organisation has no root key.
   */
  async #settle(organisation: string): Promise<"done" | "other_owner" | null> {
    const taken = await this.#servedRootKey(organisation);
    if (taken === null) return null;
    const { keys, rootKey } = await this.#kept(organisation);
    const own = rootKey === toBase64Url(taken);
    if (own) {
      await this.#nameReceivingKey();
      const path = { device: this.#device };
      for (const { share } of Object.values(keys)) {
        const body = { share };
        need(await this.#client.put("/identity/key-shares/{device}", { path, body }));
      }
    }
    await this.#change(organisation, (kept) => {
      if (own) return { ...kept, unfinished: false };
      // Keys that the hub took before stay, whatever it answers now.
      return kept.unfinished
        ? { ...NOTHING, ...(kept.keptFor && { keptFor: kept.keptFor }) }
        : kept;
    });
    return own ? "done" : "other_owner";
  }

  /**
   * Fetches what was shared with this device, and tells the hub its receiving
   * key while there is nothing. A share that does not open goes from the hub,
   * so that the owners and admins see that the device needs it again. A voice
   * key for which the hub keeps no share any more was replaced, or may not
   * speak here, and goes. The root key of a finished set-up stays until a
   * change that it signed took it out of use: this can be the one device that
   * has it, and no word of the hub alone may cost the organisation its
   * identity. What a set-up makes meanwhile stays as well. A share that the
   * asked root key would have to vouch for waits for the person's answer.
   */
  async receive(organisation: string, viewer?: ViewerInUse): Promise<HeldKeys> {
    await this.#receive(organisation, viewer);
    return this.read(organisation);
  }

  /** What `receive` does. It answers the hub's time, or this device's if the hub names none. */
  async #receive(organisation: string, viewer?: ViewerInUse): Promise<number> {
    const { session } = this.#options;
    if ((await this.read(organisation)).unfinished) await this.#settle(organisation);
    // The answer says nothing about a key that came to this device after it.
    const before = await this.#kept(organisation);
    const query = { organisation };
    const answer = await this.#client.get("/identity/key-shares", { query });
    const { shares } = need(answer);
    const now = (answer.ok ? hubTime(answer.headers) : null) ?? this.#clock();
    if (shares.length === 0) await this.#nameReceivingKey();
    if (before.unfinished) return now;
    const came = shares.map((share) => ({ share, bytes: fromBase64(share) }));
    const kindOf = (bytes: Uint8Array): KeyKind => (bytes[5] === 2 ? "root" : "voice");
    if (!came.some(({ bytes }) => kindOf(bytes) === "voice")) {
      await this.#change(organisation, (kept) => {
        const { voice, ...keys } = kept.keys;
        if (voice === undefined || voice.key !== before.keys.voice?.key) return kept;
        return { ...kept, keys };
      });
    }
    const idOf = (bytes: Uint8Array) => toHex(bytes.subarray(22, 54));
    const holds = ({ keys }: Kept, bytes: Uint8Array) => {
      const key = keys[kindOf(bytes)];
      return key !== undefined && this.#idOf(key.key) === idOf(bytes);
    };
    // Another root key shows in a share that the old one does not vouch for, or
    // in that the hub dropped the shares of the old one. Or it can be the one that
    // this device made, if the answer to that was lost.
    const root = came.some(({ bytes }) => kindOf(bytes) === "root");
    const moved = came.some(({ bytes }) => !holds(before, bytes)) || (before.keys.root && !root);
    if (moved || before.next !== undefined) {
      await this.refresh(organisation, viewer).catch((error: unknown) => {
        // What the directory shows does not follow from the root key kept here, which stays.
        if (!(error instanceof CryptoError)) throw error;
      });
      await this.#finishChange(organisation);
    }
    for (const { share, bytes } of came) {
      const kind = kindOf(bytes);
      const current = await this.#kept(organisation);
      const keyId = idOf(bytes);
      if (holds(current, bytes)) continue;
      try {
        const [rootKey, key] = await this.#expected(organisation, kind, keyId);
        session.openShare(fromHex(organisation), key, bytes).dispose();
        const pin = toBase64Url(rootKey);
        await this.#change(organisation, (kept) =>
          kept.unfinished || kept.rootKey !== pin
            ? kept
            : {
                ...kept,
                keys: { ...kept.keys, [kind]: { key: toBase64Url(key), share } },
                damaged: kept.damaged.filter((damaged) => damaged !== kind),
              },
        );
      } catch (error: unknown) {
        if (!(error instanceof CryptoError)) throw error;
        if (current.asked !== undefined) continue;
        const { unfinished } = await this.#change(organisation, (kept) =>
          kept.unfinished
            ? kept
            : { ...kept, damaged: [...new Set<KeyKind>([...kept.damaged, kind])] },
        );
        // It was compared with the root key that a set-up made meanwhile.
        if (unfinished) break;
        const dropped = { organisation, key_id: keyId };
        need(await this.#client.delete("/identity/key-shares", { query: dropped }));
      }
    }
    return now;
  }

  /**
   * The voice of `organisation` for one post, for `PublishOptions.voice`: it
   * takes what the hub shares with this device now, as `receive` does, so a
   * key that was replaced signs nothing more. `null` if this device has none.
   */
  async voice(organisation: string, viewer?: ViewerInUse): Promise<Voice | null> {
    const now = await this.#receive(organisation, viewer);
    const { keys, unfinished } = await this.#kept(organisation);
    if (keys.voice === undefined || unfinished) return null;
    const key = this.#open(organisation, keys.voice);
    try {
      const session = key.session(this.#options.session);
      return { session, createdAt: unixSeconds(now - (now % 60)) };
    } finally {
      key.dispose();
    }
  }

  /**
   * The members whose devices can get a key, for an owner or admin. Whom the
   * hub does not list any more, the person confirms anew if they come back.
   */
  async members(organisation: string): Promise<KeyMember[]> {
    const { crypto, session } = this.#options;
    const members = new Map<string, KeyDevice[]>();
    const owners = new Set<string>();
    let cursor: string | null | undefined = null;
    do {
      const query = { organisation, ...(cursor !== null && { cursor }) };
      const page: components["schemas"]["ReceivingDevices"] = need(
        await this.#client.get("/identity/receiving-keys", { query }),
      );
      for (const { account, owner, key_id, recorded_at, receiving_key, shares } of page.devices) {
        if (owner) owners.add(account);
        const device = { account, id: key_id, addedAt: recorded_at, holds: shares };
        const devices = members.get(account) ?? [];
        members.set(account, [...devices, { ...device, receivingKey: receiving_key }]);
      }
      cursor = page.next_cursor ?? null;
    } while (cursor !== null);
    const { confirmed } = await this.#change(organisation, (kept) => {
      const known = Object.entries(kept.confirmed);
      const listed = known.filter(([account]) => members.has(account));
      if (listed.length === known.length) return kept;
      return { ...kept, confirmed: Object.fromEntries(listed) };
    });
    return this.#verifying([...members.keys()], (viewer) =>
      [...members].map(([account, devices]): KeyMember => {
        const rootKey = comparedKey(viewer, account);
        const code = rootKey === null ? null : compareCode(crypto, rootKey);
        const own = account === session.accountText;
        const known = own && code !== null ? { code, kind: "root" as const } : confirmed[account];
        const state = known === undefined ? "no" : known.code === code ? known.kind : "other_code";
        const cameBackAt = viewer.cameBackAt(fromHex(account));
        return { account, owner: owners.has(account), code, confirmed: state, cameBackAt, devices };
      }),
    );
  }

  /**
   * Remembers on this device that the person compared `code` with the member,
   * and for `root` also that they know the member to be an owner.
   */
  async confirm(organisation: string, account: string, code: string, kind: KeyKind): Promise<void> {
    await this.#change(organisation, (kept) => {
      const known = kept.confirmed[account];
      if (known?.code === code && known.kind === "root") return kept;
      return { ...kept, confirmed: { ...kept.confirmed, [account]: { code, kind } } };
    });
  }

  /**
   * Shares a key that this device holds with `devices`. It answers
   * `unconfirmed`, and shares no further, at a device whose account the person
   * has not confirmed for this key, with the root key that the directory shows
   * now. The hub says who is an owner, so `voice` never covers `root`.
   */
  async share(
    organisation: string,
    kind: KeyKind,
    devices: readonly KeyDevice[],
  ): Promise<"shared" | "unconfirmed"> {
    const { crypto, session } = this.#options;
    const { keys, confirmed } = await this.#kept(organisation);
    const key = this.#open(organisation, keys[kind]);
    try {
      return await this.#verifying(
        devices.map(({ account }) => account),
        async (viewer) => {
          for (const { account, id, receivingKey } of devices) {
            const path = { key_id: id };
            const { answer } = need(
              await this.#client.get("/directory/key-standings/{key_id}", { path }),
            );
            const sealed = await checkWithPins(this.#client, viewer, undefined, (failed) => {
              const rootKey = comparedKey(viewer, account);
              const code = rootKey === null ? null : compareCode(crypto, rootKey);
              const known = confirmed[account];
              const covered = known?.code === code && (kind === "voice" || known.kind === "root");
              if (code === null || !(account === session.accountText || covered)) {
                return "unconfirmed";
              }
              try {
                return key.shareWith({
                  viewer,
                  account: fromHex(account),
                  standing: fromBase64(answer),
                  receivingKey: fromBase64(receivingKey),
                });
              } catch (error: unknown) {
                failed(account, error);
                return error;
              }
            });
            if (sealed === "unconfirmed") return sealed;
            if (!(sealed instanceof Uint8Array)) throw sealed;
            const body = { share: toBase64Url(sealed) };
            const to = { path: { device: id }, body };
            need(await this.#client.put("/identity/key-shares/{device}", to));
          }
          return "shared";
        },
      );
    } finally {
      key.dispose();
    }
  }

  async #nameReceivingKey(): Promise<void> {
    const { session } = this.#options;
    const receiving_key = toBase64Url(session.receivingKey(this.#clock()));
    need(await this.#client.put("/identity/receiving-key", { body: { receiving_key } }));
  }

  /** The root key of `organisation` and the key `keyId` that a share of `kind` must carry. */
  async #expected(organisation: string, kind: KeyKind, keyId: string) {
    const kept = (await this.#kept(organisation)).rootKey;
    if (kept === null) throw new CryptoError("wrong_signer");
    const rootKey = fromBase64(kept);
    if (kind === "root") return [rootKey, rootKey] as const;
    const path = { key_id: keyId };
    const { answer } = need(await this.#client.get("/directory/key-standings/{key_id}", { path }));
    const id = fromHex(organisation);
    const vouchedFor = (pin: (viewer: ViewerState) => void) =>
      this.#verifying([], (viewer) => {
        pin(viewer);
        const [entry]: [string, string | null][] = JSON.parse(
          viewer.keyStandings(id, [fromBase64(answer)]),
        );
        if (entry === undefined || entry[1] !== null) throw new CryptoError("wrong_signer");
        return [rootKey, fromBase64(entry[0])] as const;
      });
    try {
      return await vouchedFor((viewer) => viewer.pinOwnRootKey(id, rootKey));
    } catch (error: unknown) {
      // A voice key goes on after a change, so an earlier root key can have certified it.
      if (!(error instanceof CryptoError && error.code === "wrong_signer")) throw error;
      const served = await this.#served(organisation);
      if (served === null) throw error;
      return vouchedFor((viewer) => pinAgreed(viewer, id, served, rootKey));
    }
  }

  /** The root key that the directory shows for `organisation`, as at first contact, or `null`. */
  async #servedRootKey(organisation: string): Promise<Uint8Array | null> {
    const answer = await this.#served(organisation);
    if (answer === null) return null;
    const id = fromHex(organisation);
    return this.#verifying([], (viewer) => {
      pinOrganisation(viewer, id, answer, null, () => true);
      return viewer.pinnedRootKey(id);
    });
  }

  /** Runs `run` with a viewer state that has pinned the root keys of `accounts`. */
  async #verifying<T>(
    accounts: readonly string[],
    run: (viewer: ViewerState, certificates: Certificates) => T | Promise<T>,
  ): Promise<T> {
    const viewer = await this.#options.viewer();
    try {
      const { certificates } = need(await this.#client.get("/directory/hub-keys"));
      addCertificates(viewer, certificates);
      const error = await pinAccounts(this.#client, viewer, new Set(accounts), undefined);
      if (error !== null && !(error instanceof ApiProblem && error.status === 404)) throw error;
      return await run(viewer, certificates);
    } finally {
      viewer.dispose();
    }
  }

  #idOf(key: string): string {
    return toHex(this.#options.crypto.contentId(fromBase64(key)).subarray(1));
  }

  /** `key` as this device keeps it. Disposes of the handle. */
  #sealed(key: OrganisationKey): KeptKey {
    const share = toBase64Url(key.shareWithSelf(this.#options.session));
    const kept = { key: toBase64Url(key.verifyingKey), share };
    key.dispose();
    return kept;
  }

  #open(organisation: string, kept: KeptKey | undefined): OrganisationKey {
    if (kept === undefined) throw new CryptoError("invalid_input");
    const [key, share] = [fromBase64(kept.key), fromBase64(kept.share)];
    return this.#options.session.openShare(fromHex(organisation), key, share);
  }

  async #kept(organisation: string): Promise<Kept> {
    return (await this.#stored()).organisations[organisation] ?? NOTHING;
  }

  /**
   * What the store has for this device. Keys sealed to another device key are
   * lost, and so is what does not have the form that `#change` writes: the next
   * change writes over it. A store that fails to answer throws, so nothing is
   * written over what it may hold.
   */
  async #stored(): Promise<Stored> {
    return this.#parse(await this.#options.store.get("organisation-keys"));
  }

  #parse(bytes: Uint8Array | null): Stored {
    const none = { device: this.#device, organisations: {} };
    if (bytes === null) return none;
    let stored: Partial<Stored> | null;
    try {
      stored = JSON.parse(new TextDecoder().decode(bytes));
    } catch {
      return none;
    }
    if (stored?.device !== this.#device || !isRecord(stored.organisations)) return none;
    const whole = Object.entries(stored.organisations).filter(([, kept]) => isWhole(kept));
    return { device: this.#device, organisations: Object.fromEntries(whole) };
  }

  /**
   * Changes what the store has of `organisation`, also while another tab does.
   * `change` answers what it got where nothing changes, and `null` to forget it.
   */
  async #change(organisation: string, change: (kept: Kept) => Kept | null): Promise<Kept> {
    return (await this.#changeAll([organisation], change))[organisation] ?? NOTHING;
  }

  /** `#change` of several in one write. It answers all that the store has then. */
  async #changeAll(
    ids: readonly string[],
    change: (kept: Kept, organisation: string) => Kept | null,
  ): Promise<Stored["organisations"]> {
    const { store, session } = this.#options;
    // The hub lists the organisations, and the own account must never be one:
    // its root key comes from this device alone.
    if (ids.includes(session.accountText)) throw new CryptoError("invalid_input");
    for (;;) {
      const before = await store.get("organisation-keys");
      const { device, organisations } = this.#parse(before);
      const next = { ...organisations };
      let changed = false;
      for (const id of ids) {
        const kept = next[id] ?? NOTHING;
        const after = change(kept, id);
        if (after === kept) continue;
        changed = true;
        if (after === null) delete next[id];
        else next[id] = after;
      }
      if (!changed) return organisations;
      const stored: Stored = { device, organisations: next };
      const bytes = new TextEncoder().encode(JSON.stringify(stored));
      if (await store.replace("organisation-keys", before, bytes)) return next;
    }
  }
}

/**
 * The root key whose code a person compares with a member. Also that of one who
 * came back by mail: `members` hands out the date with it, and `share` takes it
 * only once the person confirmed its code.
 */
function comparedKey(viewer: ViewerState, account: string): Uint8Array | null {
  const id = fromHex(account);
  return viewer.wayBackOf(id)?.rootKey ?? viewer.pinnedRootKey(id);
}

/**
 * `pinAgreed` in the state in use, if there is one. The hub can have signed
 * `answer` with a key that no answer brought to that state yet.
 */
function pinInUse(
  viewer: ViewerInUse | undefined,
  certificates: Certificates,
  organisation: Uint8Array,
  answer: ServedRootKey,
  agreed: Uint8Array | null,
): void {
  const state = viewer?.();
  if (state === undefined || agreed === null) return;
  addCertificates(state, certificates);
  pinAgreed(state, organisation, answer, agreed);
}

function heldOf({ keys, damaged, unfinished, replacing, next }: Kept): Omit<HeldKeys, "asked"> {
  const held = (["voice", "root"] as const).filter((kind) => keys[kind] !== undefined);
  return {
    held: unfinished ? [] : held,
    damaged,
    unfinished,
    replacing: replacing !== undefined,
    changing: next !== undefined,
  };
}
