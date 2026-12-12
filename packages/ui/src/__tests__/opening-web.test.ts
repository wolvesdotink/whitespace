import { type Animatable, animateOnWeb, planOpening } from "../components/openingPlan";

type FakeAnimation = {
  onfinish: (() => void) | null;
  oncancel: (() => void) | null;
  cancel: jest.Mock;
};

/** An element whose animations the test can finish or cancel by hand. */
function fakeElement() {
  const animations: FakeAnimation[] = [];
  const element = {
    animate: jest.fn(() => {
      const animation: FakeAnimation = { onfinish: null, oncancel: null, cancel: jest.fn() };
      // Cancelling a running animation fires its cancel event.
      animation.cancel.mockImplementation(() => animation.oncancel?.());
      animations.push(animation);
      return animation as unknown as Animation;
    }),
  };
  return { element: element as Animatable, animations };
}

const plan = { reduced: false, factor: 1 };

describe("animateOnWeb", () => {
  it("reports done when the frame has faded", () => {
    const surface = fakeElement();
    const ring = fakeElement();
    const done = jest.fn();
    animateOnWeb(surface.element, ring.element, plan, done);
    expect(done).not.toHaveBeenCalled();
    surface.animations[0]?.onfinish?.();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["the frame is missing", () => null, () => fakeElement().element],
    ["the ring is missing", () => fakeElement().element, () => null],
    ["the frame cannot animate", () => ({}), () => fakeElement().element],
    ["the ring cannot animate", () => fakeElement().element, () => ({})],
  ])("reports done at once when %s", (_, surface, ring) => {
    const done = jest.fn();
    expect(() => animateOnWeb(surface(), ring(), plan, done)).not.toThrow();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it("reports done when something else cancels the fade", () => {
    const surface = fakeElement();
    const done = jest.fn();
    animateOnWeb(surface.element, fakeElement().element, plan, done);
    surface.animations[0]?.cancel();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it("reports done when something else cancels the ring", () => {
    const ring = fakeElement();
    const done = jest.fn();
    animateOnWeb(fakeElement().element, ring.element, plan, done);
    ring.animations[0]?.cancel();
    expect(done).toHaveBeenCalledTimes(1);
  });

  it("says nothing when a finish event arrives after its cleanup", () => {
    const surface = fakeElement();
    const done = jest.fn();
    const stop = animateOnWeb(surface.element, fakeElement().element, plan, done);
    stop();
    surface.animations[0]?.onfinish?.();
    expect(done).not.toHaveBeenCalled();
  });

  it("does not report done when its own cleanup cancels the fade", () => {
    const surface = fakeElement();
    const ring = fakeElement();
    const done = jest.fn();
    const stop = animateOnWeb(surface.element, ring.element, plan, done);
    stop();
    expect(surface.animations[0]?.cancel).toHaveBeenCalled();
    expect(ring.animations[0]?.cancel).toHaveBeenCalled();
    expect(done).not.toHaveBeenCalled();
  });
});

describe("planOpening", () => {
  it.each([
    [59, false, undefined],
    [259, false, { reduced: true, factor: 1 }],
    [100, true, { reduced: true, factor: 100 / 150 }],
    [320, false, { reduced: false, factor: 0.5 }],
    [900, false, { reduced: false, factor: 1 }],
  ])("plans %d ms with reduced motion %s", (remaining, preference, expected) => {
    expect(planOpening(remaining, preference)).toEqual(expected);
  });
});
