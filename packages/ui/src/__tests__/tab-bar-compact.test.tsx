import { act, fireEvent, screen, within } from "@testing-library/react-native";
import { isLiquidGlassAvailable } from "expo-glass-effect";
import { useState } from "react";
import { AccessibilityInfo, Animated, Platform, StyleSheet } from "react-native";
import { TabBar, type TabBarItem } from "../components/TabBar";
import { renderWithTheme } from "../test-utils";
import { tabBarMotion } from "../tokens/motion";
import { iconSize, layout, space, tabBarCompact, touch } from "../tokens/scale";

const ITEMS: TabBarItem[] = [
  { key: "home", label: "Home", icon: "home" },
  { key: "explore", label: "Explore", icon: "compass" },
  { key: "create", label: "Create", icon: "create" },
  { key: "messages", label: "Messages", icon: "message" },
  { key: "profile", label: "Profile", icon: "user" },
];

type Settings = { reduceMotion: boolean | null; screenReader: boolean | null };

let platform: { restore: () => void } | undefined;

/**
 * Sets what the system reports. `null` is a lookup that has not answered
 * yet. Events change nothing here, so each test starts from these answers.
 */
function settings({ reduceMotion, screenReader }: Settings) {
  const answer = (value: boolean | null) =>
    value === null ? new Promise<boolean>(() => {}) : Promise.resolve(value);
  jest
    .spyOn(AccessibilityInfo, "isReduceMotionEnabled")
    .mockImplementation(() => answer(reduceMotion));
  jest
    .spyOn(AccessibilityInfo, "isScreenReaderEnabled")
    .mockImplementation(() => answer(screenReader));
  jest.spyOn(AccessibilityInfo, "isReduceTransparencyEnabled").mockResolvedValue(false);
}

type SettingEvent = "reduceMotionChanged" | "screenReaderChanged";

/**
 * Lets a test change a setting while the bar is on screen, as the system
 * does when the user flips it in Settings. Returns the function that sends
 * the change.
 */
function liveSettings() {
  const handlers = new Map<string, (value: boolean) => void>();
  jest.spyOn(AccessibilityInfo, "addEventListener").mockImplementation((event, listener) => {
    handlers.set(event, listener as (value: boolean) => void);
    return { remove: () => {} } as ReturnType<typeof AccessibilityInfo.addEventListener>;
  });
  return (event: SettingEvent, value: boolean) => act(async () => handlers.get(event)?.(value));
}

// The native driver runs the spring outside JavaScript, and Jest has no
// native side, so the stand-in jumps to the end and records the call. With
// `hold` set, it stops half way instead and stays running, as a spring that
// is still moving, and `stopped` counts the springs stopped early.
let spring: jest.SpyInstance;
let hold = false;
let stopped = 0;

beforeEach(() => {
  platform = jest.replaceProperty(Platform, "OS", "android");
  settings({ reduceMotion: false, screenReader: false });
  spring = jest.spyOn(Animated, "spring").mockImplementation((value, config) => {
    const target = config.toValue as number;
    let running = false;
    return {
      start: (done?: (result: { finished: boolean }) => void) => {
        if (hold) {
          running = true;
          (value as Animated.Value).setValue(0.5);
          return;
        }
        (value as Animated.Value).setValue(target);
        done?.({ finished: true });
      },
      stop: () => {
        if (running) stopped += 1;
        running = false;
      },
      reset: () => {},
    };
  });
  hold = false;
  stopped = 0;
});
afterEach(() => {
  platform?.restore();
  jest.restoreAllMocks();
  jest.mocked(isLiquidGlassAvailable).mockReturnValue(false);
});

let setCompact: (compact: boolean) => void = () => {};

function Harness({
  initial,
  onSelect,
  onExpand,
}: {
  initial: boolean;
  onSelect: jest.Mock;
  onExpand: jest.Mock;
}) {
  const [compact, set] = useState(initial);
  setCompact = set;
  return (
    <TabBar
      items={ITEMS}
      selectedKey="home"
      onSelect={onSelect}
      onExpand={onExpand}
      compact={compact}
      positionLabel={(item, position, count) => `${item.label} ${position}/${count}`}
      testID="bar"
    />
  );
}

const show = async (compact: boolean) => {
  const onSelect = jest.fn();
  const onExpand = jest.fn();
  await renderWithTheme(<Harness initial={compact} onSelect={onSelect} onExpand={onExpand} />);
  return { onSelect, onExpand };
};

type Instance = ReturnType<typeof screen.getByTestId>;
type Transform = { scale?: number; translateY?: number }[];
const motionStyle = () =>
  StyleSheet.flatten((screen.getByTestId("bar-motion").props as { style?: object }).style) as {
    transform?: Transform;
    transformOrigin?: unknown;
  };
const transformOf = () => {
  const parts = Object.assign({}, ...(motionStyle().transform ?? []));
  return { scale: parts.scale ?? 1, translateY: parts.translateY ?? 0 };
};

/**
 * Where a point of the capsule `y` pt below its top lands, from the
 * transform and origin the bar rendered. As in CSS, the last transform in
 * the list applies first, around the origin.
 */
function transformedY(y: number, height: number) {
  const { transform = [], transformOrigin } = motionStyle();
  const origins: Record<string, number> = { top: 0, center: height / 2, bottom: height };
  const origin = typeof transformOrigin === "string" ? origins[transformOrigin] : undefined;
  if (origin === undefined) throw new Error(`Unknown transform origin ${String(transformOrigin)}`);
  let point = y - origin;
  for (const part of [...transform].reverse()) {
    if (part.scale !== undefined) point *= part.scale;
    if (part.translateY !== undefined) point += part.translateY;
  }
  return point + origin;
}

const isCompact = () => transformOf().scale < 1;

type Box = Partial<
  Record<
    | "flexBasis"
    | "flexGrow"
    | "minWidth"
    | "minHeight"
    | "padding"
    | "borderWidth"
    | "position"
    | "top"
    | "bottom"
    | "pointerEvents"
    | "backgroundColor",
    number | string
  >
>;
const styleOf = (id: string) =>
  StyleSheet.flatten(
    (screen.getByTestId(id, { includeHiddenElements: true }).props as { style?: object }).style,
  ) as Box;
const num = (value: number | string | undefined) => (typeof value === "number" ? value : 0);

/**
 * Lays out the tab layer as flexbox would, from the styles the bar rendered:
 * each tab gets its basis plus its share of the rest by its grow factor.
 * `width` is the width of the bar's frame. Returns each tab's start and end.
 */
function hitBoxes(width: number) {
  const styles = ITEMS.map((item) => styleOf(`tab-${item.key}`));
  const basis = styles.reduce((sum, style) => sum + num(style.flexBasis), 0);
  const grow = styles.reduce((sum, style) => sum + num(style.flexGrow), 0);
  let start = 0;
  return styles.map((style) => {
    const size = num(style.flexBasis) + (num(style.flexGrow) * (width - basis)) / grow;
    const box = { start, end: start + size, minWidth: num(style.minWidth) };
    start += size;
    return box;
  });
}

/**
 * Where each icon's centre is when the capsule is at `scale`, measured from
 * the frame's start. The icons share the capsule's inner width equally, and
 * the capsule scales around its centre.
 */
function iconCentres(width: number, scale: number) {
  const capsule = styleOf("bar-capsule");
  const inner = num(capsule.padding) + num(capsule.borderWidth);
  const slot = (width - 2 * inner) / ITEMS.length;
  return ITEMS.map((_, index) => {
    const full = inner + slot * (index + 0.5);
    return width / 2 + (full - width / 2) * scale;
  });
}

/** The capsule's height in its full form, from the styles it rendered. */
function capsuleHeight() {
  const capsule = styleOf("bar-capsule");
  const slot = styleOf("tab-home-slot");
  return num(slot.minHeight) + 2 * (num(capsule.padding) + num(capsule.borderWidth));
}

/** The bar's frame at a given window width: the window less the bar's side padding. */
const frameWidth = (windowWidth: number) =>
  Math.min(windowWidth - 2 * space.xl, layout.maxContentWidth);

const switchOnGlass = () => {
  platform?.restore();
  platform = jest.replaceProperty(Platform, "OS", "ios");
  jest.mocked(isLiquidGlassAvailable).mockReturnValue(true);
};

describe("TabBar compact form", () => {
  it("is full unless the caller asks for the compact form", async () => {
    await show(false);
    expect(isCompact()).toBe(false);
    expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
  });

  it("shrinks and lowers the capsule with a spring on the native driver", async () => {
    await show(false);
    await act(async () => setCompact(true));
    expect(spring).toHaveBeenLastCalledWith(
      expect.anything(),
      expect.objectContaining({ toValue: 1, useNativeDriver: true, ...tabBarMotion.spring }),
    );
    expect(isCompact()).toBe(true);
    expect(transformOf().scale).toBeCloseTo(tabBarCompact.scale, 2);
    expect(transformOf().translateY).toBeCloseTo(tabBarCompact.lower, 2);
  });

  it("grows back when the caller stops asking", async () => {
    await show(true);
    await act(async () => setCompact(false));
    expect(spring).toHaveBeenLastCalledWith(
      expect.anything(),
      expect.objectContaining({ toValue: 0, useNativeDriver: true }),
    );
    expect(isCompact()).toBe(false);
    expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
  });

  // Glass must not fade: UIKit drops the effect at low opacity, on the
  // glass view or on any view above it. The bar moves by transform alone.
  it.each([
    ["full", false],
    ["compact", true],
  ])("never changes the opacity of the capsule or any view above it, %s", async (_, compact) => {
    await show(compact);
    const outer = screen.getByTestId("bar");
    const chain: Instance[] = [];
    let node: Instance | null = screen.getByTestId("bar-capsule");
    while (node !== null) {
      chain.push(node);
      if (node === outer) break;
      node = node.parent;
    }
    expect(chain.at(-1)).toBe(outer);
    expect(chain.map((view) => (view.props as { testID?: string }).testID)).toEqual(
      expect.arrayContaining(["bar-capsule", "bar-motion", "bar-frame", "bar"]),
    );
    for (const view of chain) {
      const style = StyleSheet.flatten((view.props as { style?: object }).style) ?? {};
      expect(style).not.toHaveProperty("opacity");
      expect((view.props as { opacity?: unknown }).opacity).toBeUndefined();
    }
  });

  it("puts the tabs in a layer beside the capsule, which the compact form does not scale", async () => {
    await show(true);
    const motion = screen.getByTestId("bar-motion");
    const list = screen.getByTestId("bar-list");
    for (const item of ITEMS) {
      expect(within(motion).queryByTestId(`tab-${item.key}`)).toBeNull();
      expect(within(list).getByTestId(`tab-${item.key}`)).toBeOnTheScreen();
      // The icon is in the capsule and scales with it.
      expect(
        within(motion).getByTestId(`tab-${item.key}-icon`, { includeHiddenElements: true }),
      ).toBeOnTheScreen();
    }
    expect(within(motion).queryByTestId("bar-list")).toBeNull();
    expect(list.parent).toBe(motion.parent);
    expect(styleOf("bar-list")).not.toHaveProperty("transform");
    // The capsule takes no touches, so only the tabs do.
    expect(styleOf("bar-motion").pointerEvents).toBe("none");
    expect(styleOf("bar-list").pointerEvents).toBe("box-none");
    expect(styleOf("bar-frame").pointerEvents).toBe("box-none");
  });

  it.each([
    ["the fallback", false],
    ["Liquid Glass", true],
  ])("gives each tab at least 44 pt in both forms with %s", async (_, glass) => {
    if (glass) switchOnGlass();
    await show(true);
    expect(styleOf("bar-capsule").borderWidth ?? 0).toBe(glass ? 0 : 1);
    // The narrowest phone the app supports, and the widest frame.
    for (const width of [frameWidth(320), frameWidth(390), layout.maxContentWidth]) {
      for (const box of hitBoxes(width)) {
        expect(box.end - box.start).toBeGreaterThanOrEqual(touch.min);
      }
    }
    // The layer is the full capsule's height plus the lowering, unscaled.
    const list = styleOf("bar-list");
    expect(list).toMatchObject({ position: "absolute", top: 0, bottom: -tabBarCompact.lower });
    const height = capsuleHeight() - num(list.top) - num(list.bottom);
    expect(height).toBeGreaterThanOrEqual(touch.min);
    for (const item of ITEMS) {
      expect(styleOf(`tab-${item.key}`)).toMatchObject({
        minWidth: touch.min,
        minHeight: touch.min,
      });
    }
  });

  it("stays wide enough for every icon on a phone zoomed to 200 percent", async () => {
    await show(false);
    const [first = 0, second = 0] = iconCentres(num(styleOf("bar-frame").minWidth), 1);
    expect(second - first).toBeGreaterThanOrEqual(touch.min);
  });

  it("keeps each icon inside its own tab, in both forms and between them", async () => {
    await show(true);
    const half = iconSize.medium / 2;
    for (const width of [frameWidth(320), frameWidth(390), layout.maxContentWidth]) {
      const boxes = hitBoxes(width);
      for (const scale of [1, 0.95, 0.9, 0.85, tabBarCompact.scale]) {
        iconCentres(width, scale).forEach((centre, index) => {
          const box = boxes[index];
          expect(centre - half * scale).toBeGreaterThanOrEqual(box?.start ?? Number.NaN);
          expect(centre + half * scale).toBeLessThanOrEqual(box?.end ?? Number.NaN);
        });
      }
    }
  });

  it("shrinks the capsule towards its bottom edge", async () => {
    await show(true);
    expect(motionStyle().transformOrigin).toBe("bottom");
  });

  it("covers the capsule with the tab layer in both forms and between them", async () => {
    await show(false);
    const height = capsuleHeight();
    const list = styleOf("bar-list");
    const covered = () => {
      expect(transformedY(0, height)).toBeGreaterThanOrEqual(num(list.top));
      expect(transformedY(height, height)).toBeLessThanOrEqual(height - num(list.bottom));
    };
    covered();
    // Half way, from the transform the bar renders there.
    hold = true;
    await act(async () => setCompact(true));
    expect(transformOf().scale).toBeGreaterThan(tabBarCompact.scale);
    expect(transformOf().scale).toBeLessThan(1);
    covered();
    hold = false;
    await act(async () => setCompact(false));
    await act(async () => setCompact(true));
    expect(transformOf().scale).toBeCloseTo(tabBarCompact.scale, 2);
    covered();
  });

  it("keeps the tab layer as it is while the capsule moves", async () => {
    await show(false);
    const before = ITEMS.map((item) => styleOf(`tab-${item.key}`));
    const layer = styleOf("bar-list");
    hold = true;
    await act(async () => setCompact(true));
    // Half way: the capsule is between its forms.
    expect(transformOf().scale).toBeCloseTo(1 - (1 - tabBarCompact.scale) / 2, 2);
    expect(ITEMS.map((item) => styleOf(`tab-${item.key}`))).toEqual(before);
    expect(styleOf("bar-list")).toEqual(layer);
    // And on the way back.
    await act(async () => setCompact(false));
    expect(ITEMS.map((item) => styleOf(`tab-${item.key}`))).toEqual(before);
  });

  it("shows the press behind the icon in the capsule", async () => {
    await show(true);
    expect(styleOf("tab-explore-slot").backgroundColor).toBeUndefined();
    await fireEvent(screen.getByTestId("tab-explore"), "pressIn");
    expect(styleOf("tab-explore-slot").backgroundColor).toBeDefined();
    expect(styleOf("tab-home-slot").backgroundColor).toBeUndefined();
    await fireEvent(screen.getByTestId("tab-explore"), "pressOut");
    expect(styleOf("tab-explore-slot").backgroundColor).toBeUndefined();
  });

  it("keeps the roles, names and selected state of the full bar", async () => {
    await show(true);
    expect(screen.getByTestId("bar-list")).toHaveProp("role", "tablist");
    expect(screen.getAllByRole("tab")).toHaveLength(5);
    for (const item of ITEMS) {
      expect(screen.getByRole("tab", { name: item.label })).toBeOnTheScreen();
    }
    expect(screen.getByRole("tab", { selected: true })).toBe(screen.getByTestId("tab-home"));
  });

  it("grows and opens the tab at once when a compact tab is pressed", async () => {
    const { onSelect, onExpand } = await show(true);
    await fireEvent.press(screen.getByRole("tab", { name: "Explore" }));
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith("explore");
  });

  it("grows without switching when the selected tab is pressed", async () => {
    const { onSelect, onExpand } = await show(true);
    await fireEvent.press(screen.getByRole("tab", { name: "Home" }));
    expect(onExpand).toHaveBeenCalledTimes(1);
    // The caller decides what a press on the open tab does, as before.
    expect(onSelect).toHaveBeenCalledWith("home");
  });

  it("does not ask to grow when a full tab is pressed", async () => {
    const { onExpand } = await show(false);
    await fireEvent.press(screen.getByRole("tab", { name: "Explore" }));
    expect(onExpand).not.toHaveBeenCalled();
  });

  it.each(["ios", "android"] as const)(
    "stays full while a screen reader runs on %s",
    async (os) => {
      platform?.restore();
      platform = jest.replaceProperty(Platform, "OS", os);
      settings({ reduceMotion: false, screenReader: true });
      await show(true);
      expect(isCompact()).toBe(false);
      expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
    },
  );

  it("stays full with Reduce Motion on, so it does not move at all", async () => {
    settings({ reduceMotion: true, screenReader: false });
    await show(true);
    expect(isCompact()).toBe(false);
    expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
  });

  it("stays full until the system reports both settings", async () => {
    settings({ reduceMotion: null, screenReader: false });
    await show(true);
    expect(isCompact()).toBe(false);
    settings({ reduceMotion: false, screenReader: null });
    await show(true);
    expect(isCompact()).toBe(false);
  });

  it("honours a request made before the first report once the settings allow it", async () => {
    let answer: (value: boolean) => void = () => {};
    jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          answer = resolve;
        }),
    );
    const { onExpand } = await show(true);
    expect(isCompact()).toBe(false);
    await act(async () => answer(false));
    expect(isCompact()).toBe(true);
    expect(onExpand).not.toHaveBeenCalled();
  });

  it("takes the full form at once, without motion, when Reduce Motion turns on", async () => {
    const change = liveSettings();
    const { onExpand } = await show(false);
    hold = true;
    await act(async () => setCompact(true));
    expect(transformOf().scale).toBeLessThan(1);
    const springs = spring.mock.calls.length;
    await change("reduceMotionChanged", true);
    expect(stopped).toBe(1);
    expect(spring).toHaveBeenCalledTimes(springs);
    expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
    // The request is dropped, so the caller stops asking.
    expect(onExpand).toHaveBeenCalledTimes(1);
  });

  it("needs a new request to shrink after Reduce Motion turns off again", async () => {
    const change = liveSettings();
    const { onExpand } = await show(true);
    expect(isCompact()).toBe(true);
    await change("reduceMotionChanged", true);
    await change("reduceMotionChanged", false);
    // This caller ignores onExpand and keeps asking, so the old request
    // would come back if the bar kept it.
    expect(isCompact()).toBe(false);
    expect(onExpand).toHaveBeenCalled();
    await act(async () => setCompact(false));
    await act(async () => setCompact(true));
    expect(isCompact()).toBe(true);
  });

  it("takes the full form at once when a screen reader starts", async () => {
    const change = liveSettings();
    await show(true);
    const springs = spring.mock.calls.length;
    await change("screenReaderChanged", true);
    expect(spring).toHaveBeenCalledTimes(springs);
    expect(transformOf()).toEqual({ scale: 1, translateY: 0 });
  });

  it("drops the request when the screen reader stops, and shrinks on the next one", async () => {
    settings({ reduceMotion: false, screenReader: true });
    const change = liveSettings();
    const { onExpand } = await show(true);
    expect(isCompact()).toBe(false);
    await change("screenReaderChanged", false);
    expect(isCompact()).toBe(false);
    expect(onExpand).toHaveBeenCalledTimes(1);
    await act(async () => setCompact(false));
    await act(async () => setCompact(true));
    expect(isCompact()).toBe(true);
  });
});
