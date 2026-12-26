import { tabBarScroll } from "@whitespace/ui";
import {
  createTabBarMinimizer,
  type ScrollMetrics,
  type ScrollSource,
  type ScrollTrack,
  step,
} from "../navigation/tabBarMinimizer";

// A list of 3,000 pt in an 800 pt viewport: it scrolls 2,200 pt.
const at = (offset: number, contentLength = 3000): ScrollMetrics => ({
  offset,
  contentLength,
  viewportLength: 800,
});

/** Feeds the offsets to `step` in order and returns the form after each. */
function run(offsets: number[], contentLength?: number, extra: Partial<ScrollMetrics> = {}) {
  let track: ScrollTrack | undefined;
  let compact = false;
  return offsets.map((offset) => {
    const next = step(track, compact, { ...at(offset, contentLength), ...extra });
    track = next.track;
    compact = next.compact;
    return compact;
  });
}

/** Feeds whole events to `step` in order and returns the form after each. */
function runEvents(events: ScrollMetrics[]) {
  let track: ScrollTrack | undefined;
  let compact = false;
  return events.map((metrics) => {
    const next = step(track, compact, metrics);
    track = next.track;
    compact = next.compact;
    return compact;
  });
}

const { shrinkAfter, growAfter, edge, minRange } = tabBarScroll;
const START = 500;

describe("step", () => {
  it("shrinks once the list has moved past the threshold downwards", () => {
    expect(run([START, START + shrinkAfter - 1, START + shrinkAfter])).toEqual([
      false,
      false,
      true,
    ]);
  });

  it("grows once the list has moved back up past its threshold", () => {
    const down = START + 200;
    expect(run([START, down, down - growAfter + 1, down - growAfter]).slice(1)).toEqual([
      true,
      true,
      false,
    ]);
  });

  // Hysteresis: a short turn of the finger changes nothing either way.
  it("does not twitch on small turns", () => {
    const forms = run([START, START + 200, START + 195, START + 205, START + 190, START + 300]);
    expect(forms.slice(1)).toEqual([true, true, true, true, true]);
    const full = run([START, START + 10, START + 4, START + 14, START + 8]);
    expect(full).toEqual([false, false, false, false, false]);
  });

  it("measures each run from where the list turned", () => {
    // Down 20, up 5, down 20: the second run is 20 from the turn, not 35
    // from the start.
    expect(run([START, START + 20, START + 15, START + 35]).at(-1)).toBe(false);
    expect(run([START, START + 20, START + 15, START + 15 + shrinkAfter]).at(-1)).toBe(true);
  });

  it("grows at the top of the list", () => {
    expect(run([START, START + 300, edge]).slice(1)).toEqual([true, false]);
  });

  it("grows at the end of the list, so the last item clears the full bar", () => {
    const end = 3000 - 800;
    expect(run([START, START + 300, end - edge]).slice(1)).toEqual([true, false]);
  });

  it("never shrinks for a list too short to scroll far", () => {
    // It can scroll just under the minimum range.
    const content = 800 + minRange - 1;
    expect(run([0, 30, 60, minRange - 1], content)).toEqual([false, false, false, false]);
  });
});

describe("step across a change of frame", () => {
  it("does not count a new viewport height or new insets as distance", () => {
    expect(runEvents([at(START), { ...at(START), viewportLength: 500 }])).toEqual([false, false]);
    expect(runEvents([at(START), { ...at(START), insetStart: 300 }])).toEqual([false, false]);
    expect(runEvents([at(1500), { ...at(1500), insetEnd: 300, inverted: true }])).toEqual([
      false,
      false,
    ]);
  });

  it("keeps the form away from the ends, and grows at them", () => {
    expect(runEvents([at(START), at(START + 200), at(START + 200, 6000)])).toEqual([
      false,
      true,
      true,
    ]);
    // The list is now short enough that 700 pt down is its end.
    expect(runEvents([at(START), at(700), at(700, 1500)])).toEqual([false, true, false]);
  });
});

// One list per tab, as the screens have.
const sources = new Map<string, ScrollSource>();
const source = (tab: string) => {
  const known = sources.get(tab) ?? { tab, id: {} };
  sources.set(tab, known);
  return known;
};

describe("step with insets and inverted lists", () => {
  it("reads the end of a list with a bottom inset as its end", () => {
    const inset = { insetStart: 100, insetEnd: 50 };
    // The list can scroll 3,000 + 150 - 800 = 2,350 pt, so its end is at an
    // offset of 2,250. An offset of 2,200 is 50 pt short of it.
    expect(run([START, START + 200, 2200], 3000, inset).slice(1)).toEqual([true, true]);
    expect(run([START, START + 200, 2250 - edge], 3000, inset).slice(1)).toEqual([true, false]);
  });

  // An inverted list starts at its bottom, offset 0, and the user reads up.
  it("shrinks an inverted list as its offset falls, which is down on screen", () => {
    expect(run([1500, 1500 - shrinkAfter], 3000, { inverted: true })).toEqual([false, true]);
    expect(run([1500, 1500 + 200], 3000, { inverted: true })).toEqual([false, false]);
  });

  it("grows at both ends of an inverted list", () => {
    const inverted = { inverted: true };
    expect(run([1500, 1300, 2200 - edge], 3000, inverted).slice(1)).toEqual([true, false]);
    expect(run([1500, 1300, edge], 3000, inverted).slice(1)).toEqual([true, false]);
  });
});

describe("createTabBarMinimizer", () => {
  const scrollDown = (m: ReturnType<typeof createTabBarMinimizer>, tab: string) => {
    m.report(source(tab), at(START));
    m.report(source(tab), at(START + 200));
  };

  it("follows the list of the tab on screen and tells its listeners", () => {
    const m = createTabBarMinimizer();
    const listener = jest.fn();
    m.subscribe(listener);
    m.select("index");
    scrollDown(m, "index");
    expect(m.compact()).toBe(true);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("grows when the user switches tabs", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    scrollDown(m, "index");
    m.select("explore");
    expect(m.compact()).toBe(false);
  });

  it("ignores a list in a tab that is not on screen", () => {
    const m = createTabBarMinimizer();
    m.select("explore");
    scrollDown(m, "index");
    expect(m.compact()).toBe(false);
  });

  it("keeps each tab's place, so a list that comes back carries on from it", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    scrollDown(m, "index");
    m.select("explore");
    m.report(source("explore"), at(0));
    m.select("index");
    expect(m.compact()).toBe(false);
    // The feed is still 700 pt down. A small move from there is a small
    // move, not a jump from the other tab's offset.
    m.report(source("index"), at(START + 205));
    expect(m.compact()).toBe(false);
    m.report(source("index"), at(START + 200 + shrinkAfter));
    expect(m.compact()).toBe(true);
  });

  it("grows when the user presses the bar, and needs a full run to shrink again", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    scrollDown(m, "index");
    m.expand();
    expect(m.compact()).toBe(false);
    m.report(source("index"), at(START + 200 + shrinkAfter - 1));
    expect(m.compact()).toBe(false);
    m.report(source("index"), at(START + 200 + shrinkAfter));
    expect(m.compact()).toBe(true);
  });

  it("ignores a list going away that was not the one driving the tab", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    const other = { tab: "index", id: {} };
    m.report(other, at(START));
    scrollDown(m, "index");
    m.detach(other);
    expect(m.compact()).toBe(true);
  });

  it("stops telling a listener that unsubscribed", () => {
    const m = createTabBarMinimizer();
    const listener = jest.fn();
    const unsubscribe = m.subscribe(listener);
    unsubscribe();
    m.select("index");
    scrollDown(m, "index");
    expect(listener).not.toHaveBeenCalled();
  });
});
