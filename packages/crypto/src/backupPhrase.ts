// What a replaced recovery phrase does to the backups of the account
// (docs/protocol/messaging.md, section 11.3): their indexes are sealed to the
// key of the new one. The parts stay, since only an index names their keys.

import type { ApiClient } from "@whitespace/api-client";
import { Halt, need } from "./answers.ts";
import { fromBase64, fromHex, toBase64Url } from "./bytes.ts";
import type { RootKey, UnixSeconds, ViewerState, WhitespaceCrypto } from "./core.ts";
import { accountStandings, deviceKeys, keyHash } from "./directory.ts";
import { CryptoError } from "./errors.ts";

/** The backups of the account that the current phrase does not open. */
export interface BackupsLeft {
  /** Those that `resealBackups` can seal to it, with the phrase before it. */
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
 * Seals the backups that `from` opens to the key of `to`, and says what is
 * left, or `null` if the hub's answers did not say. It checks the signature of
 * each as a restore does, and leaves it on. One that its device writes
 * meanwhile is read once more, and after that left to the device.
 */
export async function sealBackupsAnew(
  crypto: WhitespaceCrypto,
  client: ApiClient,
  viewer: ViewerState,
  account: string,
  [from, to]: readonly [RootKey, RootKey],
  now: UnixSeconds,
): Promise<BackupsLeft | null> {
  const old = keyHash(crypto, from.backupKey);
  const unverified = new Set<string>();
  try {
    const keys = deviceKeys(crypto, await accountStandings(client, viewer, account));
    for (let round = 0; ; round++) {
      const { backups } = need(await client.get("/media/backups"));
      const all = backups.filter(({ recipient }) => recipient === old);
      const left = all.filter((one) => !unverified.has(`${one.device_key_id} ${one.written_at}`));
      if (left.length === 0 || round === 2) {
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
        const index = key && resealed(from, held.index, key, fromHex(account), now, to.backupKey);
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
  }
}

function resealed(
  from: RootKey,
  index: string,
  deviceKey: Uint8Array,
  account: Uint8Array,
  now: UnixSeconds,
  backupKey: Uint8Array,
): string | null {
  try {
    return toBase64Url(from.resealBackup(fromBase64(index), deviceKey, account, now, backupKey));
  } catch (error) {
    if (error instanceof CryptoError) return null;
    throw error;
  }
}
