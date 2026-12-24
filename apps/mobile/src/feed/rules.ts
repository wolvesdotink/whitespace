// What the app itself adds to the order the hub gives the following feed
// and the row of stories above it.
// The orders of the hub stand in `crates/modules/posts/src/ordering.rs`.
//
// The end of what is new: the feed has a mark after the last post that is
// newer than the newest one the person had when they last reached the mark
// on this device. Until they reached it once, everything is new, and the
// mark stands after the last post of all. What counts is the hub's
// publication time, in whole seconds, not the id of a post, which may be
// deleted by then. The time stays on this device: no request carries it,
// and nothing sent depends on it.
//
// Runs: when one account has more than `RUN_MOST` posts in a row, all
// published within `RUN_SECS`, its newest post stands for them, and the
// others open below it. This changes no order and works on the posts the
// feed holds. A run ends at a post of another account, at one the app could
// not verify, whose author it does not know, and where the new posts
// end: so a card never holds new posts together with ones from before.
//
// The row of stories: the accounts whose newest story this device has not
// shown stand first, then the others, each group newest first as the hub
// orders it. What counts is what was opened when the row was read, so
// nothing moves as the person comes back from a story. The app reads the
// names in the order of the hub, a part at a time, or the requests would
// tell what was opened.

import type { Post } from "../session/controller";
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

/**
 * How many posts in a row stand by themselves. Explore takes as many of one
 * account. The feed's sentence about its order says the number in words.
 */
const RUN_MOST = 3;

/** A run spans a day at most, so somebody who posts daily has none. */
const RUN_SECS = 86_400;

/** The runs of the feed, each as the ids of its posts, newest first. `seen` is the newest post seen. */
export function runsOf(
  items: readonly FeedEntry[],
  seen: string | null,
): readonly (readonly [string, ...string[]])[] {
  const runs: { readonly newest: Post; readonly ids: [string, ...string[]] }[] = [];
  for (const { id, post } of items) {
    const run = runs.at(-1);
    const joins =
      id !== seen &&
      post.kind === "text" &&
      run?.newest.kind === "text" &&
      run.newest.author === post.author &&
      run.newest.publishedAt - post.publishedAt <= RUN_SECS;
    if (joins) run.ids.push(id);
    else runs.push({ newest: post, ids: [id] });
  }
  return runs.map(({ ids }) => ids).filter((ids) => ids.length > RUN_MOST);
}

const publishedAt = ({ post }: FeedEntry): SeenUntil =>
  post.kind === "text" ? post.publishedAt : null;

/**
 * The newest post the person had seen, by the metadata of the feed, or null
 * if the feed holds none. A post the app could not verify has no time it
 * can trust, so it neither ends what is new nor counts as seen.
 */
export function firstSeen({ items, meta }: ListSnapshot<FeedEntry, SeenUntil>): string | null {
  const until = meta ?? null;
  const seen = items.find((entry) => {
    const at = publishedAt(entry);
    return until !== null && at !== null && at <= until;
  });
  return seen?.id ?? null;
}

/**
 * Where the mark stands: before the post it names, or with `before` null
 * after the last one. Null while the feed cannot say it: its last read
 * failed, or a page not read yet may hold more that is new.
 */
export function endOfNew(
  snapshot: ListSnapshot<FeedEntry, SeenUntil>,
): { readonly before: string | null } | null {
  if (snapshot.first.kind !== "ready") return null;
  const before = firstSeen(snapshot);
  return before !== null || snapshot.more.kind === "end" ? { before } : null;
}

/** The time to remember once the person reached the mark of a feed that holds `items`. */
export function newestOf(items: readonly FeedEntry[]): SeenUntil {
  return items.map(publishedAt).find((at) => at !== null) ?? null;
}

/** The previews of `shown`, which the hub ordered, as the row shows them. */
export function unopenedFirst<T extends { readonly newestStoryId: string }>({
  shown,
  opened,
}: {
  readonly shown: readonly T[];
  readonly opened: ReadonlySet<string>;
}): readonly T[] {
  const isOpened = ({ newestStoryId }: T) => opened.has(newestStoryId);
  return [...shown.filter((entry) => !isOpened(entry)), ...shown.filter(isOpened)];
}
