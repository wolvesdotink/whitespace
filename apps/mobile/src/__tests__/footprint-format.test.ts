import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { averageBytes, daysBetween, formatBytes } from "../footprint/format";
import { parseUsagePage } from "../footprint/store";

const intlOf = (locale: "en" | "de") => createIntl({ locale, messages: MESSAGES[locale] });

it("averages byte-seconds over days, rounded down, beyond 2^53 too", () => {
  expect(averageBytes(86_399n)).toBe(0n);
  expect(averageBytes(2n ** 53n * 86_400n + 1n)).toBe(2n ** 53n);
  expect(averageBytes(86_400n * 3000n, 3)).toBe(1000n);
});

it.each([
  ["en", 0n, "0 bytes"],
  ["en", 1n, "1 byte"],
  ["en", 999n, "999 bytes"],
  ["de", 1n, "1 Byte"],
  ["en", 1_000n, "1.0 KB"],
  ["en", 999_999n, "999.9 KB"],
  ["en", 1_000_000n, "1.0 MB"],
  ["en", 999_999_999n, "999.9 MB"],
  ["en", 1_000_000_000n, "1.0 GB"],
  ["en", 9_007_199_254_740_993n, "9,007,199.2 GB"],
  ["de", 1_234_500_000_000n, "1.234,5 GB"],
] as const)("formats bytes in %s: %s as %s", (locale, bytes, expected) => {
  expect(formatBytes(intlOf(locale), bytes).replace("\u00a0", " ")).toBe(expected);
});

it("counts calendar days, both ends included, across a month and a change of the clocks", () => {
  const day = (month: number, day: number) => ({ year: 2026, month, day });
  expect(daysBetween(day(12, 15), day(12, 15))).toBe(1);
  expect(daysBetween(day(11, 30), day(12, 1))).toBe(2);
  expect(daysBetween(day(3, 28), day(3, 30))).toBe(3);
});

describe("parseUsagePage", () => {
  const good = {
    day: "2026-12-15",
    stored_byte_seconds: "86400000000000",
    served_bytes: "52428800",
    transcode_milliseconds: "0",
  };

  it("parses a valid page", () => {
    expect(parseUsagePage({ days: [good], next_before: "2026-12-15" }, "2026-12-16")).toMatchObject(
      {
        ok: true,
        value: {
          items: [
            {
              id: "2026-12-15",
              day: { year: 2026, month: 12, day: 15 },
              storedByteSeconds: 86_400_000_000_000n,
              servedBytes: 52_428_800n,
            },
          ],
          nextCursor: "2026-12-15",
        },
      },
    );
  });

  it.each([
    ["a day that is no calendar day", { ...good, day: "2026-02-31" }],
    ["a JSON number for stored_byte_seconds", { ...good, stored_byte_seconds: 86400 as never }],
    ["a JSON number for served_bytes", { ...good, served_bytes: 100 as never }],
    ["a null stored_byte_seconds", { ...good, stored_byte_seconds: null as never }],
    ["a non-string day", { ...good, day: 20261215 as never }],
    ["a day entry that is null", null as never],
  ])("refuses %s", (_, bad) => {
    const result = parseUsagePage({ days: [bad], next_before: null }, null);
    expect(result).toMatchObject({ ok: false, problem: { kind: "footprint_unreadable" } });
  });

  it.each([
    ["a body that is null", null as never, null],
    ["a next_before on an empty page", { days: [], next_before: "2026-12-15" }, null],
    ["a next_before that is not the last day", { days: [good], next_before: "2026-12-14" }, null],
    ["a day twice", { days: [good, good], next_before: null }, null],
    ["a day that is not before the day asked for", { days: [good] }, "2026-12-15"],
  ])("refuses %s", (_, body, before) => {
    expect(parseUsagePage(body, before)).toMatchObject({
      ok: false,
      problem: { kind: "footprint_unreadable" },
    });
  });
});
