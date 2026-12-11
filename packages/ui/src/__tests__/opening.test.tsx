import { act, fireEvent, screen } from "@testing-library/react-native";
import { Animated } from "react-native";
import { Opening } from "../components/Opening";
import { Logo } from "../Logo";
import { renderWithTheme } from "../test-utils";

afterEach(() => {
  jest.restoreAllMocks();
});

it.each([
  [false, 640],
  [true, 150],
] as const)("runs one native animation with reduced motion %s", async (reducedMotion, duration) => {
  const start = jest.fn();
  const timing = jest.spyOn(Animated, "timing").mockReturnValue({
    start,
    stop: jest.fn(),
    reset: jest.fn(),
  });
  const done = jest.fn();
  const ready = jest.fn();
  await renderWithTheme(
    <Opening reducedMotion={reducedMotion} onReady={ready} onReveal={jest.fn()} onDone={done}>
      <Logo width={144} />
    </Opening>,
  );
  expect(timing).not.toHaveBeenCalled();
  const frame = screen.getByTestId("opening", { includeHiddenElements: true });
  await fireEvent(frame, "layout");
  expect(ready).toHaveBeenCalled();
  expect(timing).toHaveBeenCalledWith(
    expect.anything(),
    expect.objectContaining({ duration, useNativeDriver: true }),
  );
  await fireEvent(frame, "layout");
  expect(start).toHaveBeenCalledTimes(1);
  expect(done).not.toHaveBeenCalled();
  await act(async () => start.mock.calls[0][0]({ finished: true }));
  expect(done).toHaveBeenCalledTimes(1);
});

it("lifts immediately when startup consumed the budget", async () => {
  const timing = jest.spyOn(Animated, "timing");
  const done = jest.fn();
  await renderWithTheme(
    <Opening
      deadline={0}
      reducedMotion={false}
      onReady={jest.fn()}
      onReveal={jest.fn()}
      onDone={done}
    >
      <Logo width={144} />
    </Opening>,
  );
  await fireEvent(screen.getByTestId("opening", { includeHiddenElements: true }), "layout");
  expect(timing).not.toHaveBeenCalled();
  expect(done).toHaveBeenCalledTimes(1);
});
