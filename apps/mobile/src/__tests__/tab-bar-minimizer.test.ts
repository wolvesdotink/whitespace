import { tabBarScroll } from "@whitespace/ui";
import {
  createTabBarMinimizer,
  type ScrollMetrics,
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
function run(offsets: number[], contentLength?: number) {
  let track: ScrollTrack | undefined;
  let compact = false;
  return offsets.map((offset) => {
    const next = step(track, compact, at(offset, contentLength));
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

describe("createTabBarMinimizer", () => {
  const scrollDown = (m: ReturnType<typeof createTabBarMinimizer>, tab: string) => {
    m.report(tab, at(START));
    m.report(tab, at(START + 200));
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
    m.report("explore", at(0));
    m.select("index");
    expect(m.compact()).toBe(false);
    // The feed is still 700 pt down. A small move from there is a small
    // move, not a jump from the other tab's offset.
    m.report("index", at(START + 205));
    expect(m.compact()).toBe(false);
    m.report("index", at(START + 200 + shrinkAfter));
    expect(m.compact()).toBe(true);
  });

  it("grows when the user presses the bar, and needs a full run to shrink again", () => {
    const m = createTabBarMinimizer();
    m.select("index");
    scrollDown(m, "index");
    m.expand();
    expect(m.compact()).toBe(false);
    m.report("index", at(START + 200 + shrinkAfter - 1));
    expect(m.compact()).toBe(false);
    m.report("index", at(START + 200 + shrinkAfter));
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
