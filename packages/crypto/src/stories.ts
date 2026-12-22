// Stories over the hub's API (crates/modules/stories/README.md): publish a
// text story, delete one's own, read an account's live stories, and read
// which followed accounts have one. Every
// story this returns passed its checks first; one that fails is left out
// and counted, and one that ended by the viewer's clock is left out.

import type { ApiClient, ApiError } from "@whitespace/api-client";
import { fromBase64, fromHex } from "./bytes.ts";
import type { SignedStory, VerifiedStory, ViewerState } from "./core.ts";
import { checkedHints, type HubHints } from "./download.ts";
import { CryptoError } from "./errors.ts";

/** A verified story with the hub's metadata for its media. */
export interface ShownStory {
  readonly story: VerifiedStory;
  /** Display hints from the hub, for an image story (storage section 11). */
  readonly displayHints: HubHints | null;
  /** Content ids the hub delisted, for an image story (storage section 16). */
  readonly delisted: readonly string[];
}

/** An account's live stories that passed, newest first as the hub sent them, and how many failed and how many delisted. */
export type StoryList =
  | {
      readonly ok: true;
      readonly stories: readonly ShownStory[];
      readonly failed: number;
      readonly delisted: number;
    }
  | { readonly ok: false; readonly error: ApiError };

/**
 * Publishes `story`. Sending the same signed story again converges: the
 * hub answers with the record it signed the first time. On a lost answer,
 * send the same `story` again; after an `expired` refusal, sign anew.
 */
export async function publishStory(options: {
  readonly client: ApiClient;
  readonly story: SignedStory;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await options.client.put("/stories/{story_id}", {
    path: { story_id: options.story.storyIdText },
    body: options.story.body,
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/**
 * Deletes one of the caller's stories. The hub answers a story it deleted
 * before as it answers the first time, so a retry after a lost answer
 * succeeds.
 */
export async function deleteStory(options: {
  readonly client: ApiClient;
  /** Hex. */
  readonly storyId: string;
  readonly signal?: AbortSignal;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const answer = await options.client.delete("/stories/{story_id}", {
    path: { story_id: options.storyId },
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  return answer.ok ? { ok: true } : { ok: false, error: answer.error };
}

/** Whether `id` is a string of hex digits. */
function isHexString(id: unknown): id is string {
  return typeof id === "string" && /^[0-9a-fA-F]+$/.test(id);
}

/**
 * Reads the live stories of `account` (hex) and verifies each with
 * `viewer` against the directory answers the hub served beside them
 * (stories protocol section 9). If `viewer` has not pinned the account's
 * root key, it is pinned first from the hub's signed statement; one that
 * does not verify pins nothing, and the stories fail. A story whose
 * entry names another id, or that repeats an id, fails. A story that
 * ended by the viewer's clock (`expired`) is left out and not counted:
 * the hub lists a story until its end by its own clock, and the viewer
 * stops 300 seconds before it by its own. Store `viewer` afterwards: the
 * call can advance its floor and add keys, pins and evidence.
 *
 * A delisted image story is withheld and counted in `delisted`, not in
 * `failed`: the caller can tell "taken down" from "could not be checked".
 */
export async function readAccountStories(options: {
  readonly client: ApiClient;
  readonly viewer: ViewerState;
  readonly account: string;
  readonly signal?: AbortSignal;
}): Promise<StoryList> {
  const { client, viewer } = options;
  const signal = options.signal !== undefined && { signal: options.signal };
  const answer = await client.get("/stories/by-account/{account}", {
    path: { account: options.account },
    ...signal,
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const list = answer.data;
  const account = fromHex(options.account);
  for (const certificate of list.directory.hub_key_certificates) {
    try {
      viewer.addHubKeyCertificate(fromBase64(certificate));
    } catch {
      // A certificate that does not verify adds nothing; the stories it
      // would have covered then fail on their own.
    }
  }
  if (list.stories.length > 0 && viewer.pinnedRootKey(account) === null) {
    const statement = await client.get("/directory/accounts/{account}/root-key", {
      path: { account: options.account },
      ...signal,
    });
    if (statement.ok) {
      try {
        viewer.pinRootKey(account, fromBase64(statement.data.statement));
      } catch {
        // Nothing pinned: the stories fail on their own.
      }
    } else if (statement.error.kind === "network" && statement.error.aborted) {
      // An abort is the caller's answer, not stories that failed.
      return { ok: false, error: statement.error };
    }
  }
  const stories: ShownStory[] = [];
  const seen = new Set<string>();
  let failed = 0;
  let delistedCount = 0;
  let standings: Uint8Array[] | undefined;
  for (const entry of list.stories) {
    try {
      if (seen.has(entry.story_id)) throw new Error("a repeated story");
      seen.add(entry.story_id);
      standings ??= list.directory.key_standings.map(fromBase64);
      const story = viewer.verifyStory({
        record: fromBase64(entry.publication),
        story: fromBase64(entry.story),
        ...(entry.manifest != null && { manifest: fromBase64(entry.manifest) }),
        standings,
        requestedAccount: account,
      });
      if (story.storyIdText !== entry.story_id) throw new Error("another story id");
      // Withhold a delisted image story and count it apart.
      const { content } = story;
      if (content.kind === "image") {
        const rawDelisted: unknown = entry.delisted;
        if (!Array.isArray(rawDelisted) || !rawDelisted.every((id) => typeof id === "string")) {
          failed++;
          continue;
        }
        const original = content.imageOriginal;
        if (rawDelisted.some((id: string) => id.toLowerCase() === original)) {
          delistedCount++;
          continue;
        }
      }
      let displayHints: HubHints | null = null;
      if (content.kind === "image") {
        const raw: unknown = entry.display_hints;
        if (Array.isArray(raw)) {
          const match = raw.find(
            (h) => h != null && typeof h === "object" && h.original === content.imageOriginal,
          );
          if (match != null) displayHints = checkedHints(match);
        }
      }
      stories.push(
        Object.freeze({
          story,
          displayHints,
          delisted: Object.freeze(
            Array.isArray(entry.delisted) ? entry.delisted.filter(isHexString) : [],
          ),
        }),
      );
    } catch (error: unknown) {
      if (!(error instanceof CryptoError && error.code === "expired")) failed++;
    }
  }
  return { ok: true, stories: Object.freeze(stories), failed, delisted: delistedCount };
}

/** A followed account with a live story, as the hub names it (stories protocol section 15). */
export type FollowedStory = {
  /** Hex. */
  readonly account: string;
  /** Hex: the id of the account's newest live story. */
  readonly newestStoryId: string;
};

/**
 * Reads which accounts the caller follows have a live story, newest story
 * first, in the hub's order, which this keeps. The request is signed as the
 * caller's. The answer is a hint and holds no story: nothing in it is
 * signed, so show an account's stories only after `readAccountStories`
 * verified them.
 */
export async function readFollowedStories(options: {
  readonly client: ApiClient;
  readonly signal?: AbortSignal;
}): Promise<
  | { readonly ok: true; readonly accounts: readonly FollowedStory[] }
  | { readonly ok: false; readonly error: ApiError }
> {
  const answer = await options.client.get("/stories/following", {
    ...(options.signal !== undefined && { signal: options.signal }),
  });
  if (!answer.ok) return { ok: false, error: answer.error };
  const accounts = answer.data.accounts.map(
    (entry): FollowedStory =>
      Object.freeze({ account: entry.account, newestStoryId: entry.newest_story_id }),
  );
  return { ok: true, accounts: Object.freeze(accounts) };
}
