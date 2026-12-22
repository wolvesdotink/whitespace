import {
  averageBytes,
  averageOverDays,
  calendarDaysBetween,
  formatBytes,
} from "../footprint/format";
import { parseUsagePage } from "../footprint/store";

const plain = (text: string) => text.replace(/[\u00a0]/g, " ");

describe("averageBytes", () => {
  it("divides byte-seconds by 86400", () => {
    expect(averageBytes(86_400_000_000_000n)).toBe(1_000_000_000n);
  });

  it("rounds down", () => {
    expect(averageBytes(86_399n)).toBe(0n);
    expect(averageBytes(86_400n)).toBe(1n);
  });

  it("handles zero", () => {
    expect(averageBytes(0n)).toBe(0n);
  });

  it("handles an amount beyond 2^53", () => {
    const large = 2n ** 53n * 86_400n + 1n;
    expect(averageBytes(large)).toBe(2n ** 53n);
  });
});

describe("formatBytes", () => {
  it.each([
    ["en", 1_000n, "1.0 KB"],
    ["en", 1_500n, "1.5 KB"],
    ["en", 999_999n, "999.9 KB"],
    ["en", 1_000_000n, "1.0 MB"],
    ["en", 52_428_800n, "52.4 MB"],
    ["en", 999_999_999n, "999.9 MB"],
    ["en", 1_000_000_000n, "1.0 GB"],
    ["en", 2_400_000_000n, "2.4 GB"],
    ["de", 1_500n, "1,5 KB"],
    ["de", 2_400_000_000n, "2,4 GB"],
  ] as const)("formats %s %s as %s", (locale, bytes, expected) => {
    const result = formatBytes(locale, bytes);
    expect(result.formatted).not.toBeNull();
    expect(plain(result.formatted ?? "")).toBe(expected);
  });

  it.each([
    ["en", 0n],
    ["en", 1n],
    ["en", 42n],
    ["en", 999n],
    ["de", 0n],
    ["de", 1n],
  ] as const)("returns the count for %s %s bytes", (locale, bytes) => {
    const result = formatBytes(locale, bytes);
    expect(result.formatted).toBeNull();
    expect(result.unit).toBe("bytes");
    if (result.unit === "bytes") expect(result.count).toBe(bytes);
  });

  it("handles a whole part beyond 2^53 without losing a unit", () => {
    const bytes = 9_007_199_254_740_993_000_000_000n;
    const result = formatBytes("en", bytes);
    expect(plain(result.formatted ?? "")).toBe("9,007,199,254,740,993.0 GB");
  });
});

describe("calendarDaysBetween", () => {
  it("counts one day as 1", () => {
    expect(calendarDaysBetween("2026-12-15", "2026-12-15")).toBe(1);
  });

  it("counts two consecutive days as 2", () => {
    expect(calendarDaysBetween("2026-12-15", "2026-12-16")).toBe(2);
  });

  it("counts across a month boundary", () => {
    expect(calendarDaysBetween("2026-11-30", "2026-12-01")).toBe(2);
  });

  it("returns 0 when last is before first", () => {
    expect(calendarDaysBetween("2026-12-16", "2026-12-15")).toBe(0);
  });
});

describe("averageOverDays", () => {
  it("divides the sum of byte-seconds by 86400 times the calendar days", () => {
    expect(averageOverDays(86_400n * 3000n, 3)).toBe(1000n);
  });

  it("returns 0 for zero days", () => {
    expect(averageOverDays(3000n, 0)).toBe(0n);
  });
});

describe("parseUsagePage", () => {
  const good = {
    day: "2026-12-15",
    stored_byte_seconds: "86400000000000",
    served_bytes: "52428800",
    transcode_milliseconds: "0",
  };

  it("parses a valid page", () => {
    const result = parseUsagePage({ days: [good], next_before: "2026-12-15" }, null);
    expect(result.ok).toBe(true);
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

  it("refuses a body that is null", () => {
    const result = parseUsagePage(null as never, null);
    expect(result).toMatchObject({ ok: false, problem: { kind: "footprint_unreadable" } });
  });

  it("refuses a next_before on an empty page", () => {
    const result = parseUsagePage({ days: [], next_before: "2026-12-15" }, null);
    expect(result).toMatchObject({ ok: false, problem: { kind: "footprint_unreadable" } });
  });

  it("refuses a next_before that is not the last day", () => {
    const result = parseUsagePage({ days: [good], next_before: "2026-12-14" }, null);
    expect(result).toMatchObject({ ok: false, problem: { kind: "footprint_unreadable" } });
  });
});
