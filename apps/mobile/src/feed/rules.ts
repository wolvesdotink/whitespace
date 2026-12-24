// What the app itself adds to the order the hub gives the following feed.
// The orders of the hub stand in `crates/modules/posts/src/ordering.rs`.
//
// The end of what is new: the feed has a mark after the last post that is
// newer than the newest one the person had when they last reached the mark
// on this device. Until they reached it once, everything is new, and the
// mark stands after the last post of all. What counts is the hub's
// publication time, in whole seconds, not the id of a post, which may be
// deleted by then. The time stays on this device: no request carries it,
// and nothing sent depends on it.

import type { DeviceValue } from "../session/deviceValue";
import { storedValue } from "../session/deviceValue";
import type { FeedEntry } from "../state/accountStores";
import type { ListSnapshot } from "../state/pagedList";
import type { KeyValue } from "../stories/opened";

/**
 * When the newest post was published that the feed held as the person
 * reached the mark, in Unix seconds; null before that, or where nothing is
 * remembered.
 */
export type SeenUntil = number | null;

/** The remembered time in `storage`. Without one, or where it fails, nothing is remembered. */
export function storedFeedSeen(storage: KeyValue | undefined): DeviceValue<number> {
  return storedValue(storage, "whitespace.feedSeen", (value) =>
    typeof value === "number" ? value : null,
  );
}

const publishedAt = ({ post }: FeedEntry): SeenUntil =>
  post.kind === "text" ? post.publishedAt : null;

/**
 * Where the mark stands: before the post it names, or with `before` null
 * after the last one. Null while the feed cannot say it: its last read
 * failed, or a page not read yet may hold more that is new. A post the app
 * could not verify has no time it can trust, so it neither ends what is new
 * nor counts as seen.
 */
export function endOfNew({
  first,
  items,
  more,
  meta,
}: ListSnapshot<FeedEntry, SeenUntil>): { readonly before: string | null } | null {
  if (first.kind !== "ready") return null;
  const until = meta ?? null;
  const older = items.find((entry) => {
    const at = publishedAt(entry);
    return until !== null && at !== null && at <= until;
  });
  if (older !== undefined) return { before: older.id };
  return more.kind === "end" ? { before: null } : null;
}

/** The time to remember once the person reached the mark of a feed that holds `items`. */
export function newestOf(items: readonly FeedEntry[]): SeenUntil {
  return items.map(publishedAt).find((at) => at !== null) ?? null;
}
