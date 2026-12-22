import {
  averageBytes,
  averageOverDays,
  calendarDaysBetween,
  formatBytes,
  formatTranscoding,
} from "../footprint/format";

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
    ["en", 0n, "0 bytes"],
    ["en", 999n, "999 bytes"],
    ["en", 1_000n, "1.0 KB"],
    ["en", 1_500n, "1.5 KB"],
    ["en", 999_999n, "999.9 KB"],
    ["en", 1_000_000n, "1.0 MB"],
    ["en", 52_428_800n, "52.4 MB"],
    ["en", 999_999_999n, "999.9 MB"],
    ["en", 1_000_000_000n, "1.0 GB"],
    ["en", 2_400_000_000n, "2.4 GB"],
    ["de", 0n, "0 bytes"],
    ["de", 1_500n, "1,5 KB"],
    ["de", 2_400_000_000n, "2,4 GB"],
  ] as const)("formats %s %s as %s", (locale, bytes, expected) => {
    expect(plain(formatBytes(locale, bytes))).toBe(expected);
  });

  it("handles an amount beyond 2^53 without losing a whole unit", () => {
    const bytes = 2n ** 53n;
    const result = formatBytes("en", bytes);
    expect(result).toContain("GB");
    expect(result).not.toBe("");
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
  it("divides the sum by the number of calendar days", () => {
    expect(averageOverDays(3000n, 3)).toBe(1000n);
  });

  it("returns 0 for zero days", () => {
    expect(averageOverDays(3000n, 0)).toBe(0n);
  });
});

describe("formatTranscoding", () => {
  it("formats zero", () => {
    expect(plain(formatTranscoding(0n))).toBe("0 s");
  });

  it("formats seconds under a minute", () => {
    expect(plain(formatTranscoding(45_000n))).toBe("45 s");
  });

  it("formats minutes and seconds", () => {
    expect(plain(formatTranscoding(150_000n))).toBe("2 min 30 s");
  });
});
