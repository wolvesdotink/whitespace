// Brings back what the other devices of the account backed up
// (docs/protocol/messaging.md, sections 11.3 to 11.6). A line counts only if
// the index that names its part was signed by a device of the account.

import type { ApiError, components } from "@whitespace/api-client";
import { errorOf, need } from "./answers.ts";
import { fromBase64, toHex } from "./bytes.ts";
import { type RootKey, systemClock } from "./core.ts";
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
 * - `other_phrase`: it is sealed to other words than these, by the hub's account.
 * - `unverified`: no device of the account wrote it as it is.
 */
export interface Restored {
  /** The device that wrote it, by its device key id. */
  readonly device: string;
  /** When the hub got it. It holds nothing that came later. */
  readonly writtenAt: number;
  readonly result: "whole" | "partly" | "other_phrase" | "unverified";
}

export type RestoreResult =
  | { readonly ok: true; readonly backups: readonly Restored[] }
  | { readonly ok: false; readonly error: ApiError };

export type RestoreOptions = Pick<DownloadOptions, "addresses" | "gate" | "signal">;

type SavedLine = MessageLine & { readonly conversation: string; readonly place: number };

/** Does what `MessageBackup.restore` says. `list` gives the backups of the account. */
export async function restoreBackups(
  options: MessagesOptions,
  from: Conversations,
  list: () => Promise<readonly components["schemas"]["BackupView"][]>,
  rootKey: RootKey,
  access: RestoreOptions,
): Promise<RestoreResult> {
  const { crypto, client, session } = options;
  const chats = new Map<string, { readonly chat: SavedChat; readonly saved: MessageLine[][] }>();
  const backups: Restored[] = [];
  try {
    const { views, keys } = await from.step(async () => ({
      views: await list(),
      keys: deviceKeys(crypto, await from.standings()),
    }));
    const others = views.filter((view) => view.device_key_id !== toHex(session.deviceKeyId));
    // The newest one says who is in a conversation.
    for (const { device_key_id: device, recipient } of others.sort(
      (a, b) => b.written_at - a.written_at,
    )) {
      const path = { device_key_id: device };
      const answer = await client.get("/media/backups/{device_key_id}", { path });
      const view = need(answer, "backup_not_found");
      if (view === null) continue;
      const { written_at: writtenAt, provider_id: provider } = view;
      const index = await from.step(async () =>
        openIndex(options, from, rootKey, view.index, keys.get(device)?.key),
      );
      if (index === null) {
        const older = recipient !== keyHash(crypto, rootKey.backupKey);
        backups.push({ device, writtenAt, result: older ? "other_phrase" : "unverified" });
        continue;
      }
      const { lines, whole } = await load(options, from, index.parts, provider ?? null, access);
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
  }
}

const asKept = ({ conversation: _, place: __, ...line }: SavedLine): MessageLine => line;

/** What an index says, or `null` if this phrase does not open it or `key` did not sign it. */
function openIndex(
  { session, clock }: MessagesOptions,
  from: Conversations,
  rootKey: RootKey,
  sealed: string,
  key: Uint8Array | undefined,
): { conversations: SavedChat[]; parts: BackupPart[] } | null {
  if (key === undefined) return null;
  try {
    const now = (clock ?? systemClock)();
    const payload = rootKey.openBackup(fromBase64(sealed), key, session.account, now);
    return JSON.parse(call(() => from.messenger().readIndex(payload)));
  } catch (error) {
    if (error instanceof CryptoError) return null;
    throw error;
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
