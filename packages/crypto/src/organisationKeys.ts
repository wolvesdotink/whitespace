// The keys of organisations on this device: how an owner makes them, how a
// device gets them, and how it passes them on (identity protocol, sections
// 20.2 to 20.5).

import { type ApiClient, type ApiError, ApiProblem, type components } from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url, toHex } from "./bytes.ts";
import {
  type Clock,
  type OrganisationKey,
  type Session,
  systemClock,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts } from "./directory.ts";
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
}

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
  readonly devices: readonly KeyDevice[];
}

export interface OrganisationKeysOptions {
  readonly crypto: WhitespaceCrypto;
  readonly store: SecretStore;
  /** Makes a client that signs with a session: the device's own, or that of a voice key. */
  readonly clientOf: (session: Session) => ApiClient;
  readonly session: Session;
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

interface Kept {
  readonly keys: Partial<Readonly<Record<KeyKind, KeptKey>>>;
  /** The root key this device counts on since it got its first key, base64url. */
  readonly rootKey: string | null;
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
    return heldOf((await this.#stored()).organisations[organisation] ?? NOTHING);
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
    const { keys, rootKey } = (await this.#stored()).organisations[organisation] ?? NOTHING;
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
      return kept.unfinished ? NOTHING : kept;
    });
    return own ? "done" : "other_owner";
  }

  /**
   * Fetches what was shared with this device, and tells the hub its receiving
   * key while there is nothing. A share that does not open goes from the hub,
   * so that the owners and admins see that the device needs it again. A voice
   * key for which the hub keeps no share any more was replaced, or may not
   * speak here, and goes. The root key of a finished set-up stays: this can be
   * the one device that has it, and no answer of the hub may cost the
   * organisation its identity. What a set-up makes meanwhile stays as well.
   */
  async receive(organisation: string): Promise<HeldKeys> {
    await this.#receive(organisation);
    return this.read(organisation);
  }

  /** What `receive` does. It answers the hub's time, or this device's if the hub names none. */
  async #receive(organisation: string): Promise<number> {
    const { session } = this.#options;
    if ((await this.read(organisation)).unfinished) await this.#settle(organisation);
    // The answer says nothing about a key that came to this device after it.
    const before = (await this.#stored()).organisations[organisation] ?? NOTHING;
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
    for (const { share, bytes } of came) {
      const kind = kindOf(bytes);
      const { keys } = (await this.#stored()).organisations[organisation] ?? NOTHING;
      const keyId = toHex(bytes.subarray(22, 54));
      if (keys[kind] !== undefined && this.#idOf(keys[kind].key) === keyId) continue;
      try {
        const [rootKey, key] = await this.#expected(organisation, kind, keyId);
        session.openShare(fromHex(organisation), key, bytes).dispose();
        const pin = toBase64Url(rootKey);
        await this.#change(organisation, (kept) =>
          kept.unfinished || (kept.rootKey ?? pin) !== pin
            ? kept
            : {
                ...kept,
                rootKey: pin,
                keys: { ...kept.keys, [kind]: { key: toBase64Url(key), share } },
                damaged: kept.damaged.filter((damaged) => damaged !== kind),
              },
        );
      } catch (error: unknown) {
        if (!(error instanceof CryptoError)) throw error;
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
  async voice(organisation: string): Promise<Voice | null> {
    const now = await this.#receive(organisation);
    const { keys, unfinished } = (await this.#stored()).organisations[organisation] ?? NOTHING;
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
        const rootKey = viewer.pinnedRootKey(fromHex(account));
        const code = rootKey === null ? null : compareCode(crypto, rootKey);
        const own = account === session.accountText;
        const known = own && code !== null ? { code, kind: "root" as const } : confirmed[account];
        const state = known === undefined ? "no" : known.code === code ? known.kind : "other_code";
        return { account, owner: owners.has(account), code, confirmed: state, devices };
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
    const { keys, confirmed } = (await this.#stored()).organisations[organisation] ?? NOTHING;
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
              const rootKey = viewer.pinnedRootKey(fromHex(account));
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
    const kept = (await this.#stored()).organisations[organisation]?.rootKey ?? null;
    const rootKey = kept === null ? await this.#servedRootKey(organisation) : fromBase64(kept);
    if (rootKey === null) throw new CryptoError("wrong_signer");
    if (kind === "root") return [rootKey, rootKey] as const;
    const path = { key_id: keyId };
    const { answer } = need(await this.#client.get("/directory/key-standings/{key_id}", { path }));
    return this.#verifying([], (viewer) => {
      const id = fromHex(organisation);
      viewer.pinOwnRootKey(id, rootKey);
      const [entry]: [string, string | null][] = JSON.parse(
        viewer.keyStandings(id, [fromBase64(answer)]),
      );
      if (entry === undefined || entry[1] !== null) throw new CryptoError("wrong_signer");
      return [rootKey, fromBase64(entry[0])] as const;
    });
  }

  /** The root key that the directory shows for `account`, or `null`. */
  #servedRootKey(account: string): Promise<Uint8Array | null> {
    return this.#verifying([account], (viewer) => viewer.pinnedRootKey(fromHex(account)));
  }

  /** Runs `run` with a viewer state that has pinned the root keys of `accounts`. */
  async #verifying<T>(
    accounts: readonly string[],
    run: (viewer: ViewerState) => T | Promise<T>,
  ): Promise<T> {
    const viewer = await this.#options.viewer();
    try {
      addCertificates(viewer, need(await this.#client.get("/directory/hub-keys")).certificates);
      const error = await pinAccounts(this.#client, viewer, new Set(accounts), undefined);
      if (error !== null && !(error instanceof ApiProblem && error.status === 404)) throw error;
      return await run(viewer);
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

  /** What the store has for this device. Keys sealed to another device key are lost. */
  async #stored(): Promise<Stored> {
    return this.#parse(await this.#options.store.get("organisation-keys"));
  }

  #parse(bytes: Uint8Array | null): Stored {
    const none = { device: this.#device, organisations: {} };
    if (bytes === null) return none;
    const stored: Stored = JSON.parse(new TextDecoder().decode(bytes));
    return stored.device === this.#device ? stored : none;
  }

  /**
   * Changes what the store has of `organisation`, also while another tab does.
   * `change` answers what it got where nothing changes.
   */
  async #change(organisation: string, change: (kept: Kept) => Kept): Promise<Kept> {
    const { store } = this.#options;
    for (;;) {
      const before = await store.get("organisation-keys");
      const { device, organisations } = this.#parse(before);
      const kept = organisations[organisation] ?? NOTHING;
      const after = change(kept);
      if (after === kept) return kept;
      const next: Stored = { device, organisations: { ...organisations, [organisation]: after } };
      const bytes = new TextEncoder().encode(JSON.stringify(next));
      if (await store.replace("organisation-keys", before, bytes)) return after;
    }
  }
}

function heldOf({ keys, damaged, unfinished, replacing }: Kept): HeldKeys {
  const held = (["voice", "root"] as const).filter((kind) => keys[kind] !== undefined);
  return {
    held: unfinished ? [] : held,
    damaged,
    unfinished,
    replacing: replacing !== undefined,
  };
}
