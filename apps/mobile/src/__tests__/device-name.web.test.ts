import { deviceName } from "../session/deviceName";

const SAFARI =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Safari/605.1.15";

afterEach(() => jest.restoreAllMocks());

it.each([
  ["an iPad, whose Safari calls itself a Mac", 5, "iPad"],
  ["a Mac", 0, "Mac"],
])("names %s", (_, maxTouchPoints, name) => {
  const browser = { userAgent: SAFARI, maxTouchPoints };
  jest.spyOn(globalThis, "navigator", "get").mockReturnValue({ ...navigator, ...browser });
  expect(deviceName()).toBe(name);
});
