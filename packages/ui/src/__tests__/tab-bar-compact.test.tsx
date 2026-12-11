import { act, fireEvent, screen } from "@testing-library/react-native";
import { useState } from "react";
import { AccessibilityInfo, Animated, Platform, StyleSheet } from "react-native";
import { COMPACT_HIT_SLOP, TabBar, type TabBarItem } from "../components/TabBar";
import { renderWithTheme } from "../test-utils";
import { tabBarMotion } from "../tokens/motion";
import { tabBarCompact, touch } from "../tokens/scale";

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
}

// The native driver runs the spring outside JavaScript, and Jest has no
// native side, so the stand-in jumps to the end and records the call.
let spring: jest.SpyInstance;

beforeEach(() => {
  platform = jest.replaceProperty(Platform, "OS", "android");
  settings({ reduceMotion: false, screenReader: false });
  spring = jest.spyOn(Animated, "spring").mockImplementation((value, config) => {
    const target = config.toValue as number;
    return {
      start: (done?: (result: { finished: boolean }) => void) => {
        (value as Animated.Value).setValue(target);
        done?.({ finished: true });
      },
      stop: () => {},
      reset: () => {},
    };
  });
});
afterEach(() => {
  platform?.restore();
  jest.restoreAllMocks();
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

type Transform = { scale?: number; translateY?: number }[];
const transformOf = () => {
  const style = StyleSheet.flatten(
    (screen.getByTestId("bar-motion").props as { style?: object }).style,
  ) as { transform?: Transform };
  const parts = Object.assign({}, ...(style.transform ?? []));
  return { scale: parts.scale ?? 1, translateY: parts.translateY ?? 0 };
};

const hitSlopOf = (key: string) =>
  (screen.getByTestId(`tab-${key}`).props as { hitSlop?: unknown }).hitSlop;

const isCompact = () => hitSlopOf("home") !== undefined;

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

  // Glass must not fade: UIKit drops the effect at low opacity. The bar
  // moves by transform alone.
  it("never changes the opacity of the capsule or the views around it", async () => {
    await show(true);
    for (const id of ["bar", "bar-motion", "bar-capsule"]) {
      const style = StyleSheet.flatten((screen.getByTestId(id).props as { style?: object }).style);
      expect(style).not.toHaveProperty("opacity");
    }
  });

  it("keeps every tab's target at least 44 pt in the compact form", async () => {
    await show(true);
    for (const item of ITEMS) {
      expect(hitSlopOf(item.key)).toBe(COMPACT_HIT_SLOP);
      expect(screen.getByTestId(`tab-${item.key}`)).toHaveStyle({
        minWidth: touch.min,
        minHeight: touch.min,
      });
    }
    // The transform scales the tab and its slop together.
    expect((touch.min + 2 * COMPACT_HIT_SLOP) * tabBarCompact.scale).toBeGreaterThanOrEqual(
      touch.min,
    );
  });

  it("keeps every tab's target at least 44 pt in the full form, with no slop", async () => {
    await show(false);
    for (const item of ITEMS) {
      expect(hitSlopOf(item.key)).toBeUndefined();
      expect(screen.getByTestId(`tab-${item.key}`)).toHaveStyle({
        minWidth: touch.min,
        minHeight: touch.min,
      });
    }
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

  it("shrinks when the screen reader stops", async () => {
    let handler: ((value: boolean) => void) | undefined;
    settings({ reduceMotion: false, screenReader: true });
    jest.spyOn(AccessibilityInfo, "addEventListener").mockImplementation((event, listener) => {
      if (event === "screenReaderChanged") handler = listener as (value: boolean) => void;
      return { remove: () => {} } as ReturnType<typeof AccessibilityInfo.addEventListener>;
    });
    await show(true);
    expect(isCompact()).toBe(false);
    await act(async () => handler?.(false));
    expect(isCompact()).toBe(true);
  });
});
