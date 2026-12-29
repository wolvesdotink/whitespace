// What a new root key does to the backups of the account
// (docs/protocol/messaging.md, section 11.3): their indexes are sealed to its
// key. The parts stay, since only an index names their keys. Until each is
// done, the hub keeps the keys of the earlier ones, sealed for the root key
// (docs/protocol/identity.md, section 21.8).

import type { ApiClient } from "@whitespace/api-client";
import { Halt, need } from "./answers.ts";
import { fromBase64, readBase64, toBase64Url, toHex } from "./bytes.ts";
import type {
  BackupKeys,
  RootKey,
  Session,
  UnixSeconds,
  ViewerState,
  WhitespaceCrypto,
} from "./core.ts";
import { accountStandings, deviceKeys, keyHash } from "./directory.ts";
import { CryptoError } from "./errors.ts";

/** The backups of the account that the current phrase does not open. */
export interface BackupsLeft {
  /** Those that `resealBackups` can seal to it, with what the hub keeps of the keys before it. */
  readonly behind: number;
  /** Those that no device of the account wrote as they are. Nothing seals them again. */
  readonly unverified: number;
}

/** How many backups are not sealed to `recipient`, none of them checked, or `null` if the hub did not say. */
export async function backupsLeft(
  client: ApiClient,
  recipient: string,
): Promise<BackupsLeft | null> {
  const listed = await client.get("/media/backups");
  if (!listed.ok) return null;
  const { length: behind } = listed.data.backups.filter((one) => one.recipient !== recipient);
  return { behind, unverified: 0 };
}

/**
 * Takes the keys of the earlier backups from the hub, once it lists none that
 * needs them: `rootKey` is the id of the root key they are sealed for. If the
 * hub does not hear it, the next change brings them along.
 */
export async function dropEarlierKeys(client: ApiClient, rootKey: string): Promise<void> {
  await client.delete("/identity/earlier-backups/{root_key}", { path: { root_key: rootKey } });
}

/**
 * The keys of every backup of `account`, whose root key is `rootKey`, with
 * what the hub keeps of the `earlier` ones, or `null` if that does not open.
 * The caller disposes them.
 */
export function backupKeysOf(
  rootKey: RootKey,
  account: Uint8Array,
  earlier: string | null,
): BackupKeys | null {
  try {
    return rootKey.backupKeys(account, earlier === null ? null : fromBase64(earlier));
  } catch (error) {
    // Bytes that do not decode throw no `CryptoError`.
    if (earlier === null) throw error;
    return null;
  }
}

/**
 * Seals the backups of earlier root keys to the key of `to`, the account's
 * root key by now, and says what is left, or `null` if the hub's answers did
 * not say. What opens them is at the hub, sealed for `to`. If that does not
 * open, `from` opens those of its own, for who still has it, and without it
 * all stay `behind`. It checks the signature of each as a restore does, and
 * leaves it on. One that its device writes meanwhile is read once more, and
 * after that left to the device.
 */
export async function sealBackupsAnew(
  crypto: WhitespaceCrypto,
  client: ApiClient,
  viewer: ViewerState,
  { account, accountText }: Session,
  [from, to]: readonly [RootKey | null, RootKey],
  now: UnixSeconds,
): Promise<BackupsLeft | null> {
  const recipient = keyHash(crypto, to.backupKey);
  const unverified = new Set<string>();
  let opens: BackupKeys | null = null;
  try {
    const { earlier_backups: earlier = null } = need(await client.get("/identity/openers"));
    if (earlier !== null) opens = backupKeysOf(to, account, earlier);
    opens ??= from?.backupKeys(account, null) ?? null;
    const keys = deviceKeys(crypto, await accountStandings(client, viewer, accountText));
    for (let round = 0; ; round++) {
      const { backups } = need(await client.get("/media/backups"));
      const all = backups.filter((one) => one.recipient !== recipient);
      const left = all.filter((one) => !unverified.has(`${one.device_key_id} ${one.written_at}`));
      if (left.length === 0 || round === 2 || opens === null) {
        if (all.length === 0 && earlier !== null) {
          await dropEarlierKeys(client, toHex(to.keyId));
        }
        return { behind: left.length, unverified: all.length - left.length };
      }
      for (const { device_key_id } of left) {
        const path = { device_key_id };
        const held = need(
          await client.get("/media/backups/{device_key_id}", { path }),
          "backup_not_found",
        );
        if (held === null) continue;
        const key = keys.get(device_key_id)?.key;
        const index = key && resealed(opens, held.index, key, now, to.backupKey);
        const { written_at } = held;
        if (index == null) unverified.add(`${device_key_id} ${written_at}`);
        // What the hub does not take is in the next list.
        else
          await client.put("/media/backups/{device_key_id}", { path, body: { index, written_at } });
      }
    }
  } catch (error) {
    if (error instanceof Halt || error instanceof CryptoError) return null;
    throw error;
  } finally {
    opens?.dispose();
  }
}

function resealed(
  opens: BackupKeys,
  index: string,
  deviceKey: Uint8Array,
  now: UnixSeconds,
  backupKey: Uint8Array,
): string | null {
  const sealed = readBase64(index);
  if (sealed === null) return null;
  try {
    return toBase64Url(opens.reseal(sealed, deviceKey, now, backupKey));
  } catch (error) {
    if (error instanceof CryptoError) return null;
    throw error;
  }
}
