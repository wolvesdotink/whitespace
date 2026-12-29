// Brings back what the other devices of the account backed up
// (docs/protocol/messaging.md, sections 11.3 to 11.6). A line counts only if
// the index that names its part was signed by a device of the account.

import { type ApiError, ApiNetworkError, type components } from "@whitespace/api-client";
import { errorOf, Halt, need } from "./answers.ts";
import { backupKeysOf } from "./backupPhrase.ts";
import { readBase64, toHex } from "./bytes.ts";
import { type BackupKeys, type RootKey, systemClock } from "./core.ts";
import { deviceKeys, keyHash } from "./directory.ts";
import { type DownloadOptions, downloadImage } from "./download.ts";
import { CryptoError, call } from "./errors.ts";
import type { BackupPart, Conversations } from "./messageBackup.ts";
import type { MessageLine, MessagesOptions } from "./messages.ts";

/** A conversation as the index of a backup names it. */
export interface SavedChat {
  readonly id: string;
  readonly with: string | null;
  readonly group: {
    readonly name: string | null;
    readonly others: readonly string[];
    readonly founder?: string | null;
    readonly thread?: string | undefined;
  } | null;
  /** The conversation that this one took the place of, if the device showed both as one. */
  readonly replaces?: string | undefined;
}

/** Whether `chat` is shown as one with another of `all`: then it counts also without a message. */
export const isInChain = (
  all: readonly Pick<SavedChat, "id" | "replaces">[],
  chat: Pick<SavedChat, "id" | "replaces">,
) => chat.replaces !== undefined || all.some(({ replaces }) => replaces === chat.id);

/**
 * What became of one backup.
 *
 * - `whole`: every message of it is on this device now.
 * - `partly`: some of its parts did not come. Another call can bring the rest.
 * - `other_key`: it says that it is sealed to an earlier key, and did not
 *   open. Either what the hub keeps of those has no key for it, or somebody
 *   changed it: the library gives the same code for both.
 * - `unverified`: no device of the account wrote it as it is.
 */
export interface Restored {
  /** The device that wrote it, by its device key id. */
  readonly device: string;
  /** When the hub got it. It holds nothing that came later. */
  readonly writtenAt: number;
  readonly result: "whole" | "partly" | "other_key" | "unverified";
}

export type RestoreResult =
  | { readonly ok: true; readonly backups: readonly Restored[] }
  | { readonly ok: false; readonly error: ApiError };

export type RestoreOptions = Pick<DownloadOptions, "addresses" | "gate" | "signal">;

type SavedLine = MessageLine & { readonly conversation: string; readonly place: number };

/**
 * Does what `MessageBackup.restore` says. `list` gives the backups of the
 * account. Once `access.signal` ends it, as at a sign-out, it asks the hub for
 * nothing more and puts no line on this device.
 */
export async function restoreBackups(
  options: MessagesOptions,
  from: Conversations,
  list: (signal?: AbortSignal) => Promise<readonly components["schemas"]["BackupView"][]>,
  rootKey: RootKey,
  access: RestoreOptions,
): Promise<RestoreResult> {
  const { crypto, client, session } = options;
  const { signal } = access;
  const sends = signal && { signal };
  const goOn = () => {
    if (signal?.aborted) throw new Halt(new ApiNetworkError(true));
  };
  const chats = new Map<string, { readonly chat: SavedChat; readonly saved: MessageLine[][] }>();
  const backups: Restored[] = [];
  let opens: BackupKeys | null = null;
  try {
    const { views, keys } = await from.step(async () => ({
      views: await list(signal),
      keys: deviceKeys(crypto, await from.standings()),
    }));
    // A change that stopped halfway leaves some sealed to the key before it.
    const { earlier_backups: earlier = null } = need(
      await client.get("/identity/openers", { ...sends }),
    );
    opens = backupKeysOf(rootKey, session.account, earlier);
    opens ??= rootKey.backupKeys(session.account, null);
    const by = opens;
    const current = keyHash(crypto, rootKey.backupKey);
    const others = views.filter((view) => view.device_key_id !== toHex(session.deviceKeyId));
    // The newest one says who is in a conversation.
    for (const { device_key_id: device } of others.sort((a, b) => b.written_at - a.written_at)) {
      const path = { device_key_id: device };
      const answer = await client.get("/media/backups/{device_key_id}", { path, ...sends });
      const view = need(answer, "backup_not_found");
      if (view === null) continue;
      const { written_at: writtenAt, provider_id: provider } = view;
      const index = await from.step(async () =>
        openIndex(options, from, [by, current], view.index, keys.get(device)?.key),
      );
      if (typeof index === "string") {
        backups.push({ device, writtenAt, result: index });
        continue;
      }
      const { lines, whole } = await load(options, from, index.parts, provider ?? null, access);
      goOn();
      for (const chat of index.conversations) {
        const saved = lines.get(chat.id) ?? [];
        if (saved.length === 0 && !isInChain(index.conversations, chat)) continue;
        const known = chats.get(chat.id) ?? { chat, saved: [] };
        known.saved.push(saved.sort((a, b) => a.place - b.place).map(asKept));
        chats.set(chat.id, known);
      }
      backups.push({ device, writtenAt, result: whole ? "whole" : "partly" });
    }
    for (const { chat, saved } of chats.values()) {
      goOn();
      await from.step(() => from.merge(chat, saved));
    }
    const taken = backups.filter(({ result }) => result === "whole");
    const again = (one: { readonly device: string }) =>
      taken.some(({ device }) => device === one.device);
    await from.step(() =>
      from.save((state) => ({
        ...state,
        taken: [
          ...state.taken.filter((one) => !again(one)),
          ...taken.map(({ device, writtenAt }) => ({ device, writtenAt })),
        ],
      })),
    );
    return { ok: true, backups };
  } catch (error) {
    return { ok: false, error: errorOf(error) };
  } finally {
    opens?.dispose();
  }
}

const asKept = ({ conversation: _, place: __, ...line }: SavedLine): MessageLine => line;

/** The key that an index says it is sealed to: after the magic and the version (protocol section 11.3). */
const recipientOf = (sealed: Uint8Array) => toHex(sealed.subarray(5, 37));

/**
 * What an index says, or why it says nothing. `current` is the hash of the
 * backup key that counts now. An index names its key itself, and the hub's
 * list, which nobody signed, is not asked. Known limit: `BackupKeys.open` has
 * one code for "none of the keys fits" and for "changed, or signed by nobody
 * of the account". So one that names an earlier key is `other_key` in both
 * cases. Its messages stay out either way.
 */
function openIndex(
  { clock }: MessagesOptions,
  from: Conversations,
  [opens, current]: readonly [BackupKeys, string],
  text: string,
  key: Uint8Array | undefined,
): { conversations: SavedChat[]; parts: BackupPart[] } | "other_key" | "unverified" {
  const sealed = readBase64(text);
  if (sealed === null || key === undefined) return "unverified";
  try {
    const now = (clock ?? systemClock)();
    const payload = opens.open(sealed, key, now);
    return JSON.parse(call(() => from.messenger().readIndex(payload)));
  } catch (error) {
    if (!(error instanceof CryptoError)) throw error;
    const isOlder = error.code === "bad_signature" && recipientOf(sealed) !== current;
    return isOlder ? "other_key" : "unverified";
  }
}

/** The lines of `parts` by their conversations, from the last part on: without a network the newest come first. */
async function load(
  { crypto, fetch }: MessagesOptions,
  from: Conversations,
  parts: readonly BackupPart[],
  provider: string | null,
  access: RestoreOptions,
): Promise<{ lines: Map<string, SavedLine[]>; whole: boolean }> {
  const lines = new Map<string, SavedLine[]>();
  let whole = true;
  for (const part of [...parts].reverse()) {
    const { content_id: original, size } = part;
    const locations = provider === null ? [] : [provider];
    const image = { original, size, mediaType: null, locations };
    const sends = { ...access, ...(fetch && { fetch }), crypto, unattributed: true };
    const got = await downloadImage({ ...sends, image });
    if (!got.ok) {
      whole = false;
      // The provider answered, so another part can still come.
      if (got.attempts.some(({ outcome }) => outcome === "status")) continue;
      break;
    }
    const opened = await from.step(async () => openPart(from, part, got.bytes));
    if (opened === null) whole = false;
    for (const line of opened ?? []) {
      const known = lines.get(line.conversation) ?? [];
      known.push(line);
      lines.set(line.conversation, known);
    }
  }
  return { lines, whole };
}

function openPart(from: Conversations, part: BackupPart, bytes: Uint8Array): SavedLine[] | null {
  try {
    return JSON.parse(call(() => from.messenger().openLines(JSON.stringify(part), bytes)));
  } catch (error) {
    if (error instanceof CryptoError) return null;
    throw error;
  }
}

/**
 * The lines of one conversation from several devices as one list. Each device
 * keeps its order, and a line counts as no older than the one before it. Of
 * lines of the same second those of the last list come first. A message that
 * several have shows once, as the first of them has it.
 */
export function mergeLines(sources: readonly (readonly MessageLine[])[]): MessageLine[] {
  const known = new Set<string>();
  const timed = sources.map((lines) => {
    let at = 0;
    return lines.flatMap((line) => {
      at = Math.max(at, line.at);
      if (line.kind === "message") {
        const name = `${line.account} ${line.id ?? line.at}`;
        if (known.has(name)) return [];
        known.add(name);
      }
      return [{ at, line }];
    });
  });
  const all = timed.reverse().flat();
  return all.sort((a, b) => a.at - b.at).map(({ line }) => line);
}
