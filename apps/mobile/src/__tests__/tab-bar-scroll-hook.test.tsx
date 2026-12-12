// Drives useTabBarScroll through the props it gives a list, with a real
// minimizer and no navigator, to check each event it listens to.

import { act, render } from "@testing-library/react-native";
import { tabBarMotion, tabBarScroll } from "@whitespace/ui";
import { useState } from "react";
import type { LayoutChangeEvent, NativeScrollEvent, NativeSyntheticEvent } from "react-native";
import { ScrollView, View } from "react-native";
import { createTabBarMinimizer, type TabBarMinimizer } from "../navigation/tabBarMinimizer";
import {
  TabBarMinimizerContext,
  type TabBarScrollOptions,
  type TabBarScrollProps,
  type TabScreen,
  TabScreenContext,
  useTabBarScroll,
} from "../navigation/useTabBarScroll";

let minimizer: TabBarMinimizer;
let focused = true;
const SCREEN: TabScreen = { name: "index", isFocused: () => focused };

// The props the hook returned on the last render.
let props: TabBarScrollProps = {};
let setShowList: (show: boolean) => void = () => {};

function List({ options }: { options: TabBarScrollOptions }) {
  props = useTabBarScroll(options);
  return <ScrollView testID="list" {...props} />;
}

function Host({ options }: { options: TabBarScrollOptions }) {
  const [show, set] = useState(true);
  setShowList = set;
  return (
    <TabBarMinimizerContext value={minimizer}>
      <TabScreenContext value={SCREEN}>
        {show ? <List options={options} /> : <View testID="placeholder" />}
      </TabScreenContext>
    </TabBarMinimizerContext>
  );
}

type Inset = { top: number; bottom: number; left: number; right: number };
const inset = (top: number, bottom = 0): Inset => ({ top, bottom, left: 0, right: 0 });

/** A scroll event of a list `content` pt long in a `viewport` pt viewport. */
function event(
  offset: number,
  {
    content = 3000,
    viewport = 800,
    contentInset = inset(0),
    adjusted,
  }: Partial<{
    content: number;
    viewport: number;
    contentInset: Inset;
    adjusted: Inset;
  }> = {},
) {
  return {
    nativeEvent: {
      contentOffset: { x: 0, y: offset },
      contentSize: { width: 390, height: content },
      layoutMeasurement: { width: 390, height: viewport },
      contentInset,
      ...(adjusted !== undefined && { adjustedContentInset: adjusted }),
    },
  } as unknown as NativeSyntheticEvent<NativeScrollEvent>;
}

const layout = (height: number) =>
  ({ nativeEvent: { layout: { x: 0, y: 0, width: 390, height } } }) as LayoutChangeEvent;

type Name = "onScroll" | "onScrollBeginDrag" | "onScrollEndDrag" | "onMomentumScrollEnd";
const fire = (name: Name, e: NativeSyntheticEvent<NativeScrollEvent>) =>
  act(async () => props[name]?.(e));
const scroll = (offset: number, extra?: Parameters<typeof event>[1]) =>
  fire("onScroll", event(offset, extra));

async function show(options: TabBarScrollOptions = {}) {
  await render(<Host options={options} />);
}

const scrollDown = async () => {
  await scroll(500);
  await scroll(700);
  expect(minimizer.compact()).toBe(true);
};

const { edge, shrinkAfter } = tabBarScroll;

beforeEach(() => {
  minimizer = createTabBarMinimizer();
  minimizer.select("index");
  focused = true;
});

describe("useTabBarScroll", () => {
  it("sets the scroll event throttle to the token", async () => {
    await show();
    expect(props.scrollEventThrottle).toBe(tabBarMotion.scrollEventIntervalMs);
  });

  // On iOS the last offset of a drag may come only with the drag's end.
  it("grows when the end of a drag brings the list back to the top", async () => {
    await show();
    await scrollDown();
    await fire("onScrollEndDrag", event(edge - 1));
    expect(minimizer.compact()).toBe(false);
  });

  it("grows when the end of the momentum brings the list to its end", async () => {
    await show();
    await scrollDown();
    await fire("onMomentumScrollEnd", event(3000 - 800 - edge + 1));
    expect(minimizer.compact()).toBe(false);
  });

  it("measures a drag from where it really starts", async () => {
    await show();
    await scroll(500);
    // The list moved 400 pt with no event, then the user drags 10 pt down.
    await fire("onScrollBeginDrag", event(900));
    await scroll(910);
    expect(minimizer.compact()).toBe(false);
    await scroll(900 + shrinkAfter);
    expect(minimizer.compact()).toBe(true);
  });

  it("grows when the viewport grows and leaves the list at its end", async () => {
    await show();
    await scrollDown();
    // 700 pt down in a 3,000 pt list is now the end.
    await act(async () => props.onLayout?.(layout(2300)));
    expect(minimizer.compact()).toBe(false);
  });

  it("grows when the content shrinks and leaves the list at its end", async () => {
    await show();
    await scrollDown();
    await act(async () => props.onContentSizeChange?.(390, 1490));
    expect(minimizer.compact()).toBe(false);
  });

  it("does not count a change of size as a gesture", async () => {
    await show({ inverted: true });
    // An inverted list 500 pt from its bottom. Older items load at its far
    // end, which moves its place in reading order by 300 pt with no finger.
    await scroll(500);
    await act(async () => props.onContentSizeChange?.(390, 3300));
    await scroll(498, { content: 3300 });
    expect(minimizer.compact()).toBe(false);
  });

  // The scroll event, or the end of a gesture, brings the new height
  // before the size callback does.
  it.each(["onScroll", "onScrollEndDrag", "onMomentumScrollEnd"] as const)(
    "does not count a new size that %s brings first as a gesture",
    async (name) => {
      await show({ inverted: true });
      await scroll(500);
      // In reading order the list is now 300 pt further down, at the same
      // offset, with no finger on it.
      await fire(name, event(500, { content: 3300 }));
      expect(minimizer.compact()).toBe(false);
      // The size callback that follows changes nothing either.
      await act(async () => props.onContentSizeChange?.(390, 3300));
      expect(minimizer.compact()).toBe(false);
      // A real scroll down in the new frame still shrinks the bar.
      await scroll(500 - shrinkAfter, { content: 3300 });
      expect(minimizer.compact()).toBe(true);
    },
  );

  it("does not count a new viewport height or inset in a scroll event as a gesture", async () => {
    await show();
    await scroll(500);
    await scroll(500, { viewport: 500 });
    expect(minimizer.compact()).toBe(false);
    await scroll(500, { viewport: 500, contentInset: inset(300) });
    expect(minimizer.compact()).toBe(false);
  });

  it("keeps a run going through size callbacks that bring no new height", async () => {
    await show();
    await act(async () => props.onLayout?.(layout(800)));
    await act(async () => props.onContentSizeChange?.(390, 3000));
    await fire("onScrollBeginDrag", event(500));
    await scroll(510);
    expect(minimizer.compact()).toBe(false);
    // A change of width, and the same heights again, as a list sends on
    // rotation or after a render.
    await act(async () => props.onContentSizeChange?.(600, 3000));
    await act(async () =>
      props.onLayout?.({
        nativeEvent: { layout: { x: 0, y: 0, width: 600, height: 800 } },
      } as LayoutChangeEvent),
    );
    await act(async () => props.onContentSizeChange?.(390, 3000));
    await scroll(500 + shrinkAfter);
    expect(minimizer.compact()).toBe(true);
  });

  it("still shrinks while the list appends pages as the user scrolls down", async () => {
    await show();
    await fire("onScrollBeginDrag", event(500));
    await scroll(510);
    // A page loads: the run starts again at 510 in the longer list.
    await act(async () => props.onContentSizeChange?.(390, 6000));
    await scroll(510 + shrinkAfter - 1, { content: 6000 });
    expect(minimizer.compact()).toBe(false);
    await scroll(510 + shrinkAfter, { content: 6000 });
    expect(minimizer.compact()).toBe(true);
  });

  it("reads the insets from the scroll event", async () => {
    await show();
    const contentInset = inset(100);
    await scroll(-100, { contentInset });
    await scroll(-60, { contentInset });
    expect(minimizer.compact()).toBe(true);
  });

  it("prefers the adjusted inset where the event has one", async () => {
    await show();
    const adjusted = inset(100);
    await scroll(-100, { adjusted });
    await scroll(-60, { adjusted });
    expect(minimizer.compact()).toBe(true);
  });

  it("reads an inverted list from its bottom", async () => {
    await show({ inverted: true });
    await scroll(1500);
    await scroll(1500 - shrinkAfter);
    expect(minimizer.compact()).toBe(true);
  });

  it("grows when the list driving the bar unmounts", async () => {
    await show();
    await scrollDown();
    await act(async () => setShowList(false));
    expect(minimizer.compact()).toBe(false);
  });

  it("changes nothing while its screen is hidden, and keeps its place", async () => {
    await show();
    focused = false;
    await scroll(500);
    await scroll(700);
    expect(minimizer.compact()).toBe(false);
    focused = true;
    await scroll(710);
    expect(minimizer.compact()).toBe(false);
  });

  it("calls the screen's own handlers too", async () => {
    const handlers = {
      onScroll: jest.fn(),
      onScrollBeginDrag: jest.fn(),
      onScrollEndDrag: jest.fn(),
      onMomentumScrollEnd: jest.fn(),
      onLayout: jest.fn(),
      onContentSizeChange: jest.fn(),
    };
    await show(handlers);
    const e = event(500);
    for (const name of [
      "onScroll",
      "onScrollBeginDrag",
      "onScrollEndDrag",
      "onMomentumScrollEnd",
    ] as const) {
      await fire(name, e);
      expect(handlers[name]).toHaveBeenCalledWith(e);
    }
    const l = layout(800);
    await act(async () => props.onLayout?.(l));
    expect(handlers.onLayout).toHaveBeenCalledWith(l);
    await act(async () => props.onContentSizeChange?.(390, 3000));
    expect(handlers.onContentSizeChange).toHaveBeenCalledWith(390, 3000);
  });

  it("passes the screen's handlers through outside the tabs", async () => {
    const onScroll = jest.fn();
    await render(<List options={{ onScroll, inverted: true }} />);
    expect(props).toEqual({ onScroll });
  });
});
