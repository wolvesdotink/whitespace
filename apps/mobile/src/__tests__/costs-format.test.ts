// How the cost page writes the hub's amounts, months and days: exact at
// any size, in English and German, and as calendar dates in UTC whatever
// the device's time zone.

import { DEFAULT_LOCALE, MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { formatDay, formatMoney, formatMonth } from "../costs/format";

// A reader west of Greenwich: midnight UTC on the first of a month is the
// evening of the month before there. The formatter of dates takes its time
// zone from here unless told otherwise, as it takes the device's in the app.
const WEST = "America/Los_Angeles";
const en = createIntl({
  locale: "en",
  defaultLocale: DEFAULT_LOCALE,
  messages: MESSAGES.en,
  timeZone: WEST,
});
const de = createIntl({
  locale: "de",
  defaultLocale: DEFAULT_LOCALE,
  messages: MESSAGES.de,
  timeZone: WEST,
});

const eur = (minor: bigint) => ({ minor, currency: "EUR", digits: 2 });

/** Spaces and minus signs as plain characters, so the expectations stay readable. */
const plain = (text: string) => text.replace(/[\u00a0\u202f]/g, " ").replace(/\u2212/g, "-");

describe("an amount", () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  it("is written in the reader's language", () => {
    expect(plain(formatMoney("en", eur(538240n)))).toBe("€5,382.40");
    expect(plain(formatMoney("de", eur(538240n)))).toBe("5.382,40 €");
  });

  it("keeps every digit of a sum past 2^53 minor units", () => {
    // 2^53 + 1 = 9007199254740993, which a double rounds to …992.
    const minor = 9_007_199_254_740_993n;
    expect(plain(formatMoney("en", eur(minor)))).toBe("€90,071,992,547,409.93");
    expect(plain(formatMoney("de", eur(minor)))).toBe("90.071.992.547.409,93 €");
    const huge = 123_456_789_012_345_678_901_234_567n;
    expect(plain(formatMoney("en", eur(huge)))).toBe("€1,234,567,890,123,456,789,012,345.67");
  });

  it("needs no platform that formats a bigint, which Hermes on the phones refuses", () => {
    const Platform = Intl.NumberFormat;
    jest.spyOn(Intl, "NumberFormat").mockImplementation((locale, options) => {
      const format = new Platform(locale, options);
      for (const name of ["format", "formatToParts"] as const) {
        const own = format[name].bind(format);
        const value = (amount: unknown) => {
          if (typeof amount === "bigint") throw new TypeError("Cannot convert BigInt to number");
          return own(Number(amount));
        };
        Object.defineProperty(format, name, { value });
      }
      return format;
    });
    const shown = [plain(formatMoney("en", eur(-538240n))), plain(formatMoney("de", eur(7n)))];
    expect(shown).toEqual(["-€5,382.40", "0,07 €"]);
  });

  it("shows a fall with its sign, also below one unit", () => {
    expect(plain(formatMoney("en", eur(-2000n)))).toBe("-€20.00");
    expect(plain(formatMoney("de", eur(-2000n)))).toBe("-20,00 €");
    expect(plain(formatMoney("en", eur(-20n)))).toBe("-€0.20");
    expect(plain(formatMoney("de", eur(-5n)))).toBe("-0,05 €");
    expect(plain(formatMoney("en", eur(-123_456_789n)))).toBe("-€1,234,567.89");
  });

  it("is exactly what the language's currency formatting gives, so a copy pastes as the amount", () => {
    for (const locale of ["en", "de", "de-CH"]) {
      const platform = new Intl.NumberFormat(locale, { style: "currency", currency: "EUR" });
      for (const minor of [-2000n, -5n, 0n, 449n, 123_456_789n]) {
        expect(formatMoney(locale, eur(minor))).toBe(platform.format(Number(minor) / 100));
      }
    }
  });

  it("writes zero and amounts below one unit with their leading zero", () => {
    expect(plain(formatMoney("en", eur(0n)))).toBe("€0.00");
    expect(plain(formatMoney("en", eur(7n)))).toBe("€0.07");
    expect(plain(formatMoney("de", eur(449n)))).toBe("4,49 €");
  });

  it("follows the hub's digits, for a currency with none and one with three", () => {
    const yen = (minor: bigint) => ({ minor, currency: "JPY", digits: 0 });
    expect(plain(formatMoney("en", yen(538240n)))).toBe("¥538,240");
    expect(plain(formatMoney("de", yen(-12n)))).toBe("-12 ¥");
    const dinar = (minor: bigint) => ({ minor, currency: "KWD", digits: 3 });
    expect(plain(formatMoney("en", dinar(1_234_567n)))).toBe("KWD 1,234.567");
    expect(plain(formatMoney("de", dinar(-5n)))).toBe("-0,005 KWD");
    // The hub's digits win over the currency's own: two for the yen here.
    expect(plain(formatMoney("en", { minor: 12345n, currency: "JPY", digits: 2 }))).toBe("¥123.45");
  });
});

describe("a month and a day", () => {
  it("are the calendar month and day the hub named, west of Greenwich too", () => {
    // Without UTC, the first of November is still October there.
    expect(en.formatDate(Date.UTC(2026, 10, 1), { month: "long" })).toBe("October");
    expect(formatMonth(en, { year: 2026, month: 11 })).toBe("November 2026");
    expect(formatMonth(de, { year: 2026, month: 11 })).toBe("November 2026");
    expect(formatMonth(en, { year: 2027, month: 1 })).toBe("January 2027");
    expect(formatMonth(de, { year: 2026, month: 3 })).toBe("März 2026");
    expect(formatDay(en, { year: 2026, month: 12, day: 1 })).toBe("December 1, 2026");
    expect(formatDay(de, { year: 2026, month: 12, day: 1 })).toBe("1. Dezember 2026");
    expect(formatDay(de, { year: 2027, month: 1, day: 31 })).toBe("31. Januar 2027");
  });

  it("keep a year below 100 as it is", () => {
    expect(formatMonth(en, { year: 1, month: 1 })).toBe("January 1");
    expect(formatDay(en, { year: 99, month: 12, day: 31 })).toBe("December 31, 99");
  });
});
