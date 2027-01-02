// The choice of a version as a line and a page change, with the numbers of decision 0008.

import { choiceOf, mostLines } from "../src/choice.ts";
import type { Playback, Versions } from "../src/playback.ts";

const version = (width: number, height: number, bandwidth: number): Playback => {
  const object = { contentId: "", size: 1, locations: [], playlist: false };
  const segments = [{ object, start: 0, end: 6 }] as const;
  return {
    codecs: "",
    start: 0,
    init: object,
    playlist: object,
    width,
    height,
    bandwidth,
    segments,
  };
};
const versions: Versions = [
  version(640, 360, 0.9e6),
  version(854, 480, 1.8e6),
  version(1280, 720, 4e6),
  version(1920, 1080, 12e6),
];
const desk = { width: 1920, height: 1080 };
const card = { width: 720, height: 1280 };

/** The height of the piece chosen after one arrived over a line of `megabits` a second. */
const after = (choice: ReturnType<typeof choiceOf>, megabits: number, ahead = 30, box = desk) => {
  choice.arrived(megabits * 125_000, 1);
  return choice.next(ahead, box).height;
};

test("it starts with the smallest and goes up as far as the line carries with room to spare", () => {
  const choice = choiceOf(versions, "automatic", desk.height);
  expect(choice.next(0, desk).height).toBe(360);
  expect(after(choice, 5)).toBe(480);
  expect(after(choice, 9)).toBe(720);
  expect(after(choice, 60)).toBe(1080);
});

test("it takes no more pixels than the box shows, by the side the picture fills", () => {
  const choice = choiceOf(versions, "automatic", desk.height);
  expect(after(choice, 60, 30, card)).toBe(480);
  expect(after(choice, 60, 30, { width: 4000, height: 700 })).toBe(720);
  expect([after(choice, 60), after(choice, 60, 30, card)]).toEqual([1080, 480]);
});

test("it goes down only when little is held, and never again up to what the line did not carry", () => {
  const choice = choiceOf(versions, "automatic", desk.height);
  expect(after(choice, 20)).toBe(1080);
  expect(after(choice, 3)).toBe(1080);
  expect(after(choice, 3, 5)).toBe(480);
  expect([after(choice, 90), after(choice, 90)]).toEqual([720, 720]);
});

test("a phone gets at most 720 lines, and more only if there is nothing else", () => {
  const phone = mostLines({ width: 844, height: 390 }, true);
  const best = (of: Versions, lines: number) => after(choiceOf(of, "automatic", lines), 60);
  const [small, original] = [versions[0], version(1920, 1080, 12e6)];
  expect(best(versions, phone)).toBe(720);
  expect(best([small, original], phone)).toBe(360);
  expect(best([original], phone)).toBe(1080);
  expect(best(versions, mostLines({ width: 1180, height: 820 }, true))).toBe(1080);
  expect(best(versions, mostLines({ width: 960, height: 540 }, false))).toBe(1080);
});

test("an upright video plays with 720 lines on a phone held upright, in the page as in full screen", () => {
  const phone = mostLines({ width: 440, height: 956 }, true);
  const [first, ...rest] = versions.map((one) => version(one.height, one.width, one.bandwidth));
  const upright: Versions = [first ?? versions[0], ...rest];
  // Two pixels for each CSS pixel between the margins of a phone 440 wide.
  const [page, full] = [
    { width: 810, height: 1440 },
    { width: 816, height: 1700 },
  ];
  for (const box of [page, full]) {
    expect(after(choiceOf(upright, "automatic", phone), 60, 30, box)).toBe(1280);
    expect(after(choiceOf(versions, "automatic", phone), 60, 30, { ...box, height: 459 })).toBe(
      480,
    );
  }
});

test("who spares data gets the smallest version that still looks right, and never more than 480 lines", () => {
  const sparing = () => choiceOf(versions, "sparing", desk.height);
  expect(after(sparing(), 60, 30, { width: 786, height: 442 })).toBe(360);
  expect(after(sparing(), 60, 30, { width: 1100, height: 620 })).toBe(480);
  expect(after(sparing(), 60)).toBe(480);
  expect(after(sparing(), 1)).toBe(360);
});

test("the best quality begins with the original, also on a phone, and gives way only to a slow line", () => {
  const choice = choiceOf(versions, "best", 720);
  expect(choice.next(0, card).height).toBe(1080);
  // As fast as the video, and no room to spare.
  expect(after(choice, 13, 6, card)).toBe(1080);
  expect(after(choice, 5, 30, card)).toBe(1080);
  expect(after(choice, 5, 6, card)).toBe(480);

  const late = choiceOf(versions, "best", 720);
  late.next(0, card);
  expect([late.late(), late.next(0, card).height]).toEqual([true, 360]);
});

test("a slow line gets the version of the fewest bytes, also where a smaller picture takes more", () => {
  const thin: Versions = [version(640, 360, 0.85e6), version(854, 480, 0.5e6)];
  expect(choiceOf(thin, "automatic", desk.height).next(0, desk).height).toBe(480);
  const choice = choiceOf(thin, "best", desk.height);
  expect(choice.next(0, desk).height).toBe(480);
  expect(choice.late()).toBe(false);
  expect(after(choice, 0.3, 5)).toBe(480);
});

test("a version that somebody chose stays on a slow line, and a wish after it knows the line", () => {
  const choice = choiceOf(versions, "automatic", 720);
  expect(after(choice, 60, 30, card)).toBe(480);
  choice.choose(1080);
  expect(after(choice, 1, 0, card)).toBe(1080);
  expect(choice.late()).toBe(false);
  // The video has no such version: the next smaller one.
  choice.choose(600);
  expect(choice.next(0, card).height).toBe(480);
  choice.choose("automatic");
  expect(choice.next(30, desk).height).toBe(360);
});
