import { roundedTime } from "../src/index.ts";

test.each([
  [1, 1, "minutes"],
  [61, 2, "minutes"],
  [3_600, 60, "minutes"],
  [3_601, 2, "hours"],
  [172_800, 48, "hours"],
  [172_801, 3, "days"],
])("%i seconds are within %i %s", (seconds, number, unit) => {
  expect(roundedTime(seconds)).toEqual({ unit, number });
});
