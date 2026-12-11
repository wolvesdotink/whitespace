import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Profiler } from "react";
import { Animated } from "react-native";
import { Opening } from "../components/Opening";
import { Logo } from "../Logo";
import { ThemeProvider } from "../theme/ThemeProvider";
import { logoSize } from "../tokens/scale";

type EndCallback = (result: { finished: boolean }) => void;

/** Replaces Animated.timing with a handle the test ends by hand. */
function fakeTiming() {
  let end: EndCallback | undefined;
  const start = jest.fn((callback?: EndCallback) => {
    end = callback;
  });
  // Animated calls the end callback with finished false when it stops.
  const stop = jest.fn(() => end?.({ finished: false }));
  const timing = jest.spyOn(Animated, "timing").mockReturnValue({ start, stop, reset: jest.fn() });
  return { timing, start, stop, end: (finished: boolean) => end?.({ finished }) };
}

type Props = {
  deadline?: number;
  reducedMotion: boolean | undefined;
  onReady?: () => void;
  onReveal?: () => void;
  onDone: () => void;
};

function Subject({ deadline, reducedMotion, onReady, onReveal, onDone }: Props) {
  return (
    <ThemeProvider>
      <Opening
        {...(deadline !== undefined && { deadline })}
        reducedMotion={reducedMotion}
        onReady={onReady ?? noop}
        onReveal={onReveal ?? noop}
        onDone={onDone}
      >
        <Logo width={logoSize.opening} />
      </Opening>
    </ThemeProvider>
  );
}

function noop() {}

const frame = () => screen.getByTestId("opening", { includeHiddenElements: true });

beforeEach(() => {
  jest.useFakeTimers();
});

afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

it.each([
  [false, 640],
  [true, 150],
] as const)("runs one native animation with reduced motion %s", async (reducedMotion, duration) => {
  const { timing, start, end } = fakeTiming();
  const done = jest.fn();
  const ready = jest.fn();
  await render(<Subject reducedMotion={reducedMotion} onReady={ready} onDone={done} />);
  expect(timing).not.toHaveBeenCalled();
  await fireEvent(frame(), "layout");
  expect(ready).toHaveBeenCalled();
  expect(timing).toHaveBeenCalledWith(
    expect.anything(),
    expect.objectContaining({ duration, useNativeDriver: true }),
  );
  await fireEvent(frame(), "layout");
  expect(start).toHaveBeenCalledTimes(1);
  expect(done).not.toHaveBeenCalled();
  await act(async () => end(true));
  expect(done).toHaveBeenCalledTimes(1);
});

it("lifts at layout when startup consumed the budget, even before the preference arrives", async () => {
  const { timing } = fakeTiming();
  const done = jest.fn();
  await render(
    <Subject deadline={performance.now() + 59} reducedMotion={undefined} onDone={done} />,
  );
  await fireEvent(frame(), "layout");
  expect(timing).not.toHaveBeenCalled();
  expect(done).toHaveBeenCalledTimes(1);
});

it("lifts the overlay when something else interrupts the native animation", async () => {
  const { end } = fakeTiming();
  const done = jest.fn();
  await render(<Subject reducedMotion={false} onDone={done} />);
  await fireEvent(frame(), "layout");
  await act(async () => end(false));
  expect(done).toHaveBeenCalledTimes(1);
});

it("does not report done when it stops its own animation on unmount", async () => {
  const { stop } = fakeTiming();
  const done = jest.fn();
  const view = await render(<Subject reducedMotion={false} onDone={done} />);
  await fireEvent(frame(), "layout");
  await view.unmount();
  expect(stop).toHaveBeenCalledTimes(1);
  expect(done).not.toHaveBeenCalled();
});

it("says nothing when the animation reports its end after the unmount", async () => {
  const { end } = fakeTiming();
  const done = jest.fn();
  const view = await render(<Subject reducedMotion={false} onDone={done} />);
  await fireEvent(frame(), "layout");
  await view.unmount();
  end(true);
  expect(done).not.toHaveBeenCalled();
});

it("starts in the commit that learns the preference, with no render between sample and start", async () => {
  const { start } = fakeTiming();
  const commits = jest.fn();
  const tree = (reducedMotion: boolean | undefined) => (
    <Profiler id="opening" onRender={commits}>
      <Subject reducedMotion={reducedMotion} onDone={noop} />
    </Profiler>
  );
  const view = await render(tree(undefined));
  await fireEvent(frame(), "layout");
  commits.mockClear();
  await view.rerender(tree(false));
  expect(start).toHaveBeenCalledTimes(1);
  expect(commits).toHaveBeenCalledTimes(1);
});

it("chooses the variant from the time left when the animation starts", async () => {
  const { timing } = fakeTiming();
  const done = jest.fn();
  const deadline = performance.now() + 280;
  const view = await render(
    <Subject deadline={deadline} reducedMotion={undefined} onDone={done} />,
  );
  // 280 ms are left at layout, enough for the turn.
  await fireEvent(frame(), "layout");
  expect(timing).not.toHaveBeenCalled();
  // The preference arrives 30 ms later, when only 250 ms are left.
  await act(async () => jest.advanceTimersByTime(30));
  await view.rerender(<Subject deadline={deadline} reducedMotion={false} onDone={done} />);
  expect(timing).toHaveBeenCalledTimes(1);
  expect(timing).toHaveBeenCalledWith(
    expect.anything(),
    expect.objectContaining({ toValue: 150, duration: 150 }),
  );
});

it("scales the turn to the time left when the animation starts", async () => {
  const { timing } = fakeTiming();
  const done = jest.fn();
  const deadline = performance.now() + 400;
  const view = await render(
    <Subject deadline={deadline} reducedMotion={undefined} onDone={done} />,
  );
  await fireEvent(frame(), "layout");
  await act(async () => jest.advanceTimersByTime(80));
  await view.rerender(<Subject deadline={deadline} reducedMotion={false} onDone={done} />);
  expect(timing).toHaveBeenCalledWith(
    expect.anything(),
    expect.objectContaining({ toValue: 640, duration: 320 }),
  );
});

it("keeps one running animation when its props change mid-run", async () => {
  const { timing, stop, end } = fakeTiming();
  const first = jest.fn();
  const second = jest.fn();
  const view = await render(<Subject reducedMotion={false} onDone={first} />);
  await fireEvent(frame(), "layout");
  await view.rerender(<Subject reducedMotion={true} onDone={second} />);
  expect(timing).toHaveBeenCalledTimes(1);
  expect(stop).not.toHaveBeenCalled();
  await act(async () => end(true));
  expect(first).not.toHaveBeenCalled();
  expect(second).toHaveBeenCalledTimes(1);
});

it("reveals the app at the scaled reveal time", async () => {
  fakeTiming();
  const reveal = jest.fn();
  // 320 ms are left, half of the full turn, so the reveal at 310 ms halves too.
  await render(
    <Subject
      deadline={performance.now() + 320}
      reducedMotion={false}
      onReveal={reveal}
      onDone={noop}
    />,
  );
  await fireEvent(frame(), "layout");
  await act(async () => jest.advanceTimersByTime(154));
  expect(reveal).not.toHaveBeenCalled();
  await act(async () => jest.advanceTimersByTime(1));
  expect(reveal).toHaveBeenCalledTimes(1);
});
