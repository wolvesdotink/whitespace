import { tabBarScroll } from "@whitespace/ui";

/** Where a scrolling list is, as its scroll event reports it, in points. */
export type ScrollMetrics = {
  /** The vertical content offset as the scroll view reports it. */
  offset: number;
  /** The height of everything in the list. */
  contentLength: number;
  /** The height of the list on screen. */
  viewportLength: number;
  /**
   * The content insets above and below the content, such as the ones iOS
   * adds for bars. With an inset above, the offset at the top is minus that
   * inset. Zero when left out.
   */
  insetStart?: number;
  insetEnd?: number;
  /**
   * The list is inverted, as a chat is: offset 0 is at the bottom of the
   * screen, and a growing offset moves the content down.
   */
  inverted?: boolean;
};

/**
 * The vertical measurements that place an offset in reading order: the
 * sizes, the insets and the direction. When any of them changes, the same
 * offset can stand for another place, so positions from before and after
 * cannot be compared.
 */
export type ScrollFrame = {
  contentLength: number;
  viewportLength: number;
  insetStart: number;
  insetEnd: number;
  inverted: boolean;
};

/**
 * What one tab remembers about its list: the last place it reported, where
 * the current run in one direction started, and the frame both were
 * measured in. The places are in reading order: 0 is the top of the list as
 * the user sees it. `stale` marks a place worked out from a new size and the
 * offset of an older event, which the list may have moved since, as it does
 * when content is added above what the user sees.
 */
export type ScrollTrack = { last: number; anchor: number; frame: ScrollFrame; stale: boolean };

export type Step = { track: ScrollTrack; compact: boolean };

/**
 * Where the list is, from 0 at its top as the user sees it to `end` at its
 * bottom. The insets are added in first, and the offset is held within the
 * ends, so pull to refresh and the rubber band past either end read as
 * resting at that end. An inverted list is read from the other end.
 */
function place(m: ScrollMetrics): { y: number; end: number } {
  const start = m.insetStart ?? 0;
  const end = Math.max(0, m.contentLength + start + (m.insetEnd ?? 0) - m.viewportLength);
  const y = Math.min(Math.max(m.offset + start, 0), end);
  return { y: m.inverted === true ? end - y : y, end };
}

function frameOf(m: ScrollMetrics): ScrollFrame {
  return {
    contentLength: m.contentLength,
    viewportLength: m.viewportLength,
    insetStart: m.insetStart ?? 0,
    insetEnd: m.insetEnd ?? 0,
    inverted: m.inverted === true,
  };
}

/** Whether two frames place every offset at the same point of the list. */
export function sameFrame(a: ScrollFrame, b: ScrollFrame): boolean {
  return (
    a.contentLength === b.contentLength &&
    a.viewportLength === b.viewportLength &&
    a.insetStart === b.insetStart &&
    a.insetEnd === b.insetEnd &&
    a.inverted === b.inverted
  );
}

/** Whether the list asks for the full bar wherever it scrolls from here. */
function wantsFull(y: number, end: number): boolean {
  return end < tabBarScroll.minRange || y <= tabBarScroll.edge || y >= end - tabBarScroll.edge;
}

/**
 * Decides the bar's form from one scroll event. It is pure, so the rules can
 * be tested without a list.
 *
 * - A list that can scroll less than `minRange` keeps the bar full.
 * - Within `edge` of the top or the end the bar is full. At the end, the bar
 *   grows so the last item shows above the full bar, which is the room the
 *   list reserves.
 * - Elsewhere the bar shrinks once the list has moved `shrinkAfter` down
 *   since it last turned, and grows once it has moved `growAfter` up. A turn
 *   shorter than that changes nothing.
 * - An event measured in another frame than the last one, such as one that
 *   brings a new content height before the size callback does, rebases
 *   instead: the change of frame moves no finger, so it is not distance.
 * - So does the first event after a size callback. The callback knew the new
 *   size but only the old offset, and the list may have shifted that offset
 *   to keep the same content in view.
 */
export function step(previous: ScrollTrack | undefined, compact: boolean, m: ScrollMetrics): Step {
  const frame = frameOf(m);
  if (previous !== undefined && (previous.stale || !sameFrame(previous.frame, frame))) {
    return rebase(compact, m);
  }
  const { y, end } = place(m);
  const fresh = { last: y, anchor: y, frame, stale: false };
  if (wantsFull(y, end)) return { track: fresh, compact: false };
  if (previous === undefined) return { track: fresh, compact };
  const { last } = previous;
  let { anchor } = previous;
  // A turn starts a new run where the list turned.
  if ((y > last && last < anchor) || (y < last && last > anchor)) anchor = last;
  let next = compact;
  if (!compact && y - anchor >= tabBarScroll.shrinkAfter) next = true;
  else if (compact && anchor - y >= tabBarScroll.growAfter) next = false;
  return { track: { last: y, anchor, frame, stale: false }, compact: next };
}

/**
 * Starts a fresh run from where the list is now, with no distance counted.
 * For the start of a drag, and for a change of the list's frame, such as
 * its height, its content's height or its insets, which moves no finger.
 * The ends and the minimum range still apply, so a list that a change of
 * size leaves at its end, or too short, gets the full bar. Pass `stale` when
 * the offset is older than the sizes, so the next scroll event starts the
 * run again from where the list really is.
 */
export function rebase(compact: boolean, m: ScrollMetrics, stale = false): Step {
  const { y, end } = place(m);
  return {
    track: { last: y, anchor: y, frame: frameOf(m), stale },
    compact: compact && !wantsFull(y, end),
  };
}

/**
 * How a report counts. `scroll` is the list moving under a finger or a
 * fling: a scroll event, the end of a drag or the end of the momentum.
 * `rebase` starts a fresh run, for the start of a drag. `resize` does the
 * same for a size callback, whose offset is the last event's and may be out
 * of date, so the next scroll event starts the run once more. `track` only
 * notes where a list is whose tab is not on screen, so it changes nothing
 * now and its place is right when it returns. `track-resize` is a size
 * callback of such a list: it notes the place and that its offset may be out
 * of date, so the mark is still there when the list is back on screen.
 */
export type ReportKind = "scroll" | "rebase" | "resize" | "track" | "track-resize";

/**
 * One list that reports to the minimizer: the tab it is in, and a value
 * that is its own, so the minimizer can tell when that list goes away.
 */
export type ScrollSource = { tab: string; id: object };

/**
 * Holds the tab bar's form for the tabs layout, outside React state, so a
 * change renders the bar alone and not every screen. Each tab keeps its own
 * track, so a list that comes back into view carries on from where it was.
 * Only the tab on screen changes the form: a list still gliding in a tab the
 * user left changes nothing.
 */
export type TabBarMinimizer = {
  /** Whether the bar should be compact now. */
  compact: () => boolean;
  subscribe: (listener: () => void) => () => void;
  /** A list reports where it is. See `ReportKind`. */
  report: (source: ScrollSource, metrics: ScrollMetrics, kind?: ReportKind) => void;
  /**
   * A list went away. If it was the last to report in the tab on screen,
   * the bar grows, since nothing is left to grow it at the top or the end.
   */
  detach: (source: ScrollSource) => void;
  /** The user opened `tab`. Switching tabs grows the bar. */
  select: (tab: string) => void;
  /**
   * The bar grows, and the next shrink needs a full run: after a press on
   * it, and when the tabs come back into view, from a screen pushed over
   * them or from the background.
   */
  expand: () => void;
};

export function createTabBarMinimizer(): TabBarMinimizer {
  let compact = false;
  let active: string | undefined;
  const tracks = new Map<string, ScrollTrack>();
  // The list in each tab that reported last.
  const owners = new Map<string, object>();
  const listeners = new Set<() => void>();
  const set = (next: boolean) => {
    if (next === compact) return;
    compact = next;
    for (const listener of listeners) listener();
  };
  // A fresh run from where the list is now, so the next shrink needs the
  // full distance again and a press does not undo itself on the next event.
  const restart = (tab: string | undefined) => {
    const track = tab === undefined ? undefined : tracks.get(tab);
    if (tab !== undefined && track !== undefined) {
      tracks.set(tab, { ...track, anchor: track.last });
    }
  };
  return {
    compact: () => compact,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    report: ({ tab, id }, metrics, kind = "scroll") => {
      owners.set(tab, id);
      const live = tab === active && kind !== "track" && kind !== "track-resize";
      const current = live && compact;
      const result =
        kind === "scroll"
          ? step(tracks.get(tab), current, metrics)
          : rebase(current, metrics, kind === "resize" || kind === "track-resize");
      tracks.set(tab, result.track);
      if (live) set(result.compact);
    },
    detach: ({ tab, id }) => {
      if (owners.get(tab) !== id) return;
      owners.delete(tab);
      tracks.delete(tab);
      if (tab === active) set(false);
    },
    select: (tab) => {
      if (tab === active) return;
      active = tab;
      restart(tab);
      set(false);
    },
    expand: () => {
      restart(active);
      set(false);
    },
  };
}
