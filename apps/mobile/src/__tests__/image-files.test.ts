// Which file of a photo a frame gets: the smallest that fills it.

import { filesFor } from "../images/versions";
import { photo } from "../testing/memoryApi";

const version = (width: number, height: number) =>
  ({
    original: "c",
    contentId: `${width}`,
    size: 9,
    mediaType: 1,
    width,
    height,
    locations: [],
  }) as const;

it.each([
  ["a twentieth short", 756, "720"],
  ["more than that", 757, "1440"],
  ["none large enough", 1513, "c"],
])("takes the smallest version for a frame: %s", (_, width, expected) => {
  const image = { ...photo("c", 1), versions: [version(1440, 1440), version(720, 720)] };
  expect(filesFor(image, width)[0]?.original).toBe(expected);
});

it("takes half the pixels for who spares data, and the original for who wants the best", () => {
  const image = { ...photo("c", 1), versions: [version(1440, 1440), version(720, 720)] };
  expect(filesFor(image, 1440, "sparing")[0]?.original).toBe("720");
  expect(filesFor(image, 300, "best").map(({ original }) => original)).toEqual(["c"]);
});

it("keeps the original for a panorama version that is too low for the frame", () => {
  // The frame shows a panorama whole in width and cut in height.
  const flat = { ...photo("c", 1), versions: [version(1440, 480)] };
  expect(filesFor(flat, 720)[0]?.original).toBe("c");
});
