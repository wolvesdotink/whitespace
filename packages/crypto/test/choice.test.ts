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
  const choice = choiceOf(versions, false, desk.height);
  expect(choice.next(0, desk).height).toBe(360);
  expect(after(choice, 5)).toBe(480);
  expect(after(choice, 9)).toBe(720);
  expect(after(choice, 60)).toBe(1080);
  expect(after(choiceOf(versions, true, desk.height), 60)).toBe(360);
});

test("it takes no more pixels than the box shows, by the side the picture fills", () => {
  const choice = choiceOf(versions, false, desk.height);
  expect(after(choice, 60, 30, card)).toBe(480);
  expect(after(choice, 60, 30, { width: 4000, height: 700 })).toBe(720);
  expect([after(choice, 60), after(choice, 60, 30, card)]).toEqual([1080, 480]);
});

test("it goes down only when little is held, and never again up to what the line did not carry", () => {
  const choice = choiceOf(versions, false, desk.height);
  expect(after(choice, 20)).toBe(1080);
  expect(after(choice, 3)).toBe(1080);
  expect(after(choice, 3, 5)).toBe(480);
  expect([after(choice, 90), after(choice, 90)]).toEqual([720, 720]);
});

test("a phone gets at most 720 lines, and more only if there is nothing else", () => {
  const phone = mostLines({ width: 844, height: 390 }, true);
  const best = (of: Versions, lines: number) => after(choiceOf(of, false, lines), 60);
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
    expect(after(choiceOf(upright, false, phone), 60, 30, box)).toBe(1280);
    expect(after(choiceOf(versions, false, phone), 60, 30, { ...box, height: 459 })).toBe(480);
  }
});
