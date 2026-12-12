import { tabBarScroll } from "@whitespace/ui";
import {
  createTabBarMinimizer,
  rebase,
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

  it("never shrinks for a list that cannot scroll at all", () => {
    expect(run([0, 0, 0], 600)).toEqual([false, false, false]);
  });

  it("does not flicker under pull to refresh at the top", () => {
    expect(run([0, -40, -120, -60, 0])).toEqual([false, false, false, false, false]);
  });

  it("does not flicker when the list bounces past its end", () => {
    const end = 2200;
    expect(run([START, START + 300, end + 40, end + 90, end + 20, end]).slice(1)).toEqual([
      true,
      false,
      false,
      false,
      false,
    ]);
  });
});

describe("step across a change of frame", () => {
  // An inverted list 500 pt from its bottom. Older items load at its far
  // end, and the scroll event brings the new height before the size
  // callback does. In reading order the list moved 300 pt down, with no
  // finger on it.
  it("does not count a new content height in a scroll event as distance", () => {
    const inverted = { inverted: true };
    expect(
      runEvents([
        { ...at(500, 3000), ...inverted },
        { ...at(500, 3300), ...inverted },
        { ...at(500, 3300), ...inverted },
      ]),
    ).toEqual([false, false, false]);
  });

  it("does not count a new viewport height or new insets as distance", () => {
    expect(runEvents([at(START), { ...at(START), viewportLength: 500 }])).toEqual([false, false]);
    expect(runEvents([at(START), { ...at(START), insetStart: 300 }])).toEqual([false, false]);
    expect(runEvents([at(1500), { ...at(1500), insetEnd: 300, inverted: true }])).toEqual([
      false,
      false,
    ]);
  });

  it("measures the next run from where the list is in the new frame", () => {
    // A list that appends a page while the user scrolls down still shrinks
    // the bar once they move the full distance.
    expect(
      runEvents([
        at(START),
        at(START + 10),
        at(START + 10, 6000),
        at(START + 10 + shrinkAfter - 1, 6000),
        at(START + 10 + shrinkAfter, 6000),
      ]),
    ).toEqual([false, false, false, false, true]);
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
  // iOS reports an offset of minus the top inset at the top of the list.
  it("reads the top of a list with a top inset as its top", () => {
    const inset = { insetStart: 100 };
    // 0, 40 and 70 pt into the list: the second is past the edge, and the
    // run from the top is past the threshold.
    expect(run([-100, -60, -30], 3000, inset)).toEqual([false, true, true]);
  });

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

describe("rebase", () => {
  it("starts a fresh run and keeps the form away from the ends", () => {
    expect(rebase(true, at(1000))).toEqual({
      track: {
        last: 1000,
        anchor: 1000,
        frame: {
          contentLength: 3000,
          viewportLength: 800,
          insetStart: 0,
          insetEnd: 0,
          inverted: false,
        },
        stale: false,
      },
      compact: true,
    });
    expect(rebase(false, at(1000)).compact).toBe(false);
  });

  it("grows the bar when the list is now at its end or too short", () => {
    // The viewport grew to 2,300 pt, so 700 pt down is the end.
    expect(rebase(true, { offset: 700, contentLength: 3000, viewportLength: 2300 }).compact).toBe(
      false,
    );
    // The content shrank: the list can scroll less than the minimum range.
    expect(
      rebase(true, { offset: 50, contentLength: 800 + minRange - 1, viewportLength: 800 }).compact,
    ).toBe(false);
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

  it("starts a fresh run at the start of a drag", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    m.report(source("index"), at(START));
    // The list moved on with no event in between, then a drag starts.
    m.report(source("index"), at(START + 400), "rebase");
    m.report(source("index"), at(START + 410));
    expect(m.compact()).toBe(false);
  });

  it("starts the run again at the first event after a size callback", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    m.report(source("index"), at(START));
    // 300 pt of content arrive above the view. The callback knows the new
    // height and the old offset; the list then reports the shifted offset.
    m.report(source("index"), at(START, 3300), "resize");
    m.report(source("index"), at(START + 300, 3300));
    expect(m.compact()).toBe(false);
    m.report(source("index"), at(START + 300 + shrinkAfter - 1, 3300));
    expect(m.compact()).toBe(false);
    m.report(source("index"), at(START + 300 + shrinkAfter, 3300));
    expect(m.compact()).toBe(true);
  });

  it("only notes where a list is while its screen is hidden", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    m.report(source("index"), at(START), "track");
    m.report(source("index"), at(START + 300), "track");
    expect(m.compact()).toBe(false);
    // Back on screen, a small move from the noted place is a small move.
    m.report(source("index"), at(START + 310));
    expect(m.compact()).toBe(false);
  });

  it("grows when the list driving the tab on screen goes away", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    scrollDown(m, "index");
    m.detach(source("index"));
    expect(m.compact()).toBe(false);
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
