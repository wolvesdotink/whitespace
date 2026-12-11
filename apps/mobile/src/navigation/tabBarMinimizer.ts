import { tabBarScroll } from "@whitespace/ui";

/** Where a scrolling list is, as its scroll event reports it, in points. */
export type ScrollMetrics = {
  /** How far the list has scrolled from its top. Negative while pulled down. */
  offset: number;
  /** The height of everything in the list. */
  contentLength: number;
  /** The height of the list on screen. */
  viewportLength: number;
};

/**
 * What one tab remembers about its list: the last offset it reported, and
 * where the current run in one direction started.
 */
export type ScrollTrack = { last: number; anchor: number };

export type Step = { track: ScrollTrack; compact: boolean };

/**
 * Decides the bar's form from one scroll event. It is pure, so the rules can
 * be tested without a list.
 *
 * - A list that can scroll less than `minRange` keeps the bar full.
 * - The offset is held within the list's ends first, so pull to refresh and
 *   the rubber band past either end read as resting at that end.
 * - Within `edge` of the top or the end the bar is full. At the end, the bar
 *   grows so the last item shows above the full bar, which is the room the
 *   list reserves.
 * - Elsewhere the bar shrinks once the list has moved `shrinkAfter` down
 *   since it last turned, and grows once it has moved `growAfter` up. A turn
 *   shorter than that changes nothing.
 */
export function step(previous: ScrollTrack | undefined, compact: boolean, m: ScrollMetrics): Step {
  const end = Math.max(0, m.contentLength - m.viewportLength);
  const y = Math.min(Math.max(m.offset, 0), end);
  if (end < tabBarScroll.minRange || y <= tabBarScroll.edge || y >= end - tabBarScroll.edge) {
    return { track: { last: y, anchor: y }, compact: false };
  }
  if (previous === undefined) return { track: { last: y, anchor: y }, compact };
  const { last } = previous;
  let { anchor } = previous;
  // A turn starts a new run where the list turned.
  if ((y > last && last < anchor) || (y < last && last > anchor)) anchor = last;
  let next = compact;
  if (!compact && y - anchor >= tabBarScroll.shrinkAfter) next = true;
  else if (compact && anchor - y >= tabBarScroll.growAfter) next = false;
  return { track: { last: y, anchor }, compact: next };
}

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
  /** A list in `tab` scrolled. */
  report: (tab: string, metrics: ScrollMetrics) => void;
  /** The user opened `tab`. Switching tabs grows the bar. */
  select: (tab: string) => void;
  /** The user brought the bar back, such as with a press on it. */
  expand: () => void;
};

export function createTabBarMinimizer(): TabBarMinimizer {
  let compact = false;
  let active: string | undefined;
  const tracks = new Map<string, ScrollTrack>();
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
      tracks.set(tab, { last: track.last, anchor: track.last });
    }
  };
  return {
    compact: () => compact,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    report: (tab, metrics) => {
      const result = step(tracks.get(tab), tab === active ? compact : false, metrics);
      tracks.set(tab, result.track);
      if (tab === active) set(result.compact);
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
