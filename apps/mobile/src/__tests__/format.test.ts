import {
  DEFAULT_LOCALE,
  directionOf,
  formatCurrency,
  MESSAGES,
  regionalLocale,
  resolveLocale,
  SUPPORTED_LOCALES,
} from "@whitespace/i18n";
import { createIntl } from "react-intl";

function intlFor(locale: "en" | "de") {
  return createIntl({ locale, defaultLocale: DEFAULT_LOCALE, messages: MESSAGES[locale] });
}

// Intl uses a no-break space in some formats. Normalise so the tests read plainly.
const plain = (s: string) => s.replace(/[  ]/g, " ");

// The app shows no counted message yet, so these check the plural rules and
// date formats that the Intl polyfills and react-intl provide, with inline
// ICU messages.
const POSTS = "{count, plural, =0 {none} one {# item} other {# items}}";
const POSTS_DE = "{count, plural, =0 {keine} one {# Eintrag} other {# Einträge}}";
const TODAY = "{today, date, long}";

function format(locale: "en" | "de", message: string, values: Record<string, unknown>) {
  const intl = createIntl({ locale, messages: MESSAGES[locale], timeZone: "UTC" });
  return intl.formatters
    .getMessageFormat(message, locale, undefined, { formatters: intl.formatters })
    .format(values);
}

describe("plural messages", () => {
  it.each([
    ["en", 0, "none"],
    ["en", 1, "1 item"],
    ["en", 2, "2 items"],
    ["en", 1000, "1,000 items"],
    ["de", 0, "keine"],
    ["de", 1, "1 Eintrag"],
    ["de", 2, "2 Einträge"],
    ["de", 1000, "1.000 Einträge"],
  ] as const)("%s with count %d", (locale, count, expected) => {
    expect(format(locale, locale === "de" ? POSTS_DE : POSTS, { count })).toBe(expected);
  });
});

describe("dates", () => {
  const date = new Date(Date.UTC(2026, 11, 24, 12));
  it.each([
    ["en", "December 24, 2026"],
    ["de", "24. Dezember 2026"],
  ] as const)("%s formats a long date", (locale, expected) => {
    expect(format(locale, TODAY, { today: date })).toBe(expected);
  });
});

describe("formatCurrency", () => {
  it.each([
    ["en", 12.5, "EUR", "€12.50"],
    ["de", 12.5, "EUR", "12,50 €"],
    ["en", 1234.5, "USD", "$1,234.50"],
    ["de", 1234.5, "USD", "1.234,50 $"],
    ["de", 1000, "JPY", "1.000 ¥"],
  ] as const)("%s formats %d %s", (locale, amount, currency, expected) => {
    expect(plain(formatCurrency(intlFor(locale), amount, currency))).toBe(expected);
  });

  it("keeps the given currency whatever the locale", () => {
    expect(plain(formatCurrency(intlFor("de"), 5, "GBP"))).toBe("5,00 £");
  });

  it("rejects something that is not a currency code", () => {
    expect(() => formatCurrency(intlFor("en"), 5, "eur")).toThrow(RangeError);
    expect(() => formatCurrency(intlFor("en"), 5, "")).toThrow(RangeError);
  });
});

it("writes dates and numbers as the region of the language shown does, or as that language alone", () => {
  expect(regionalLocale(["fr-FR", "en-GB", "en-US"], "en")).toBe("en-GB");
  expect(regionalLocale(["en-GB", "DE-at"], "de")).toBe("de-AT");
  expect(regionalLocale(["en"], "en")).toBe("en");
  expect(regionalLocale(["fr-FR"], "en")).toBe("en");
  // A tag that Intl throws on.
  expect(regionalLocale(["en-GB@calendar"], "en")).toBe("en");
});

describe("resolveLocale", () => {
  const pick = (preferred: string[]) => resolveLocale(preferred, SUPPORTED_LOCALES, DEFAULT_LOCALE);

  it("matches exact tags and languages", () => {
    expect(pick(["de"])).toBe("de");
    expect(pick(["de-AT"])).toBe("de");
    expect(pick(["de_CH"])).toBe("de");
    expect(pick(["en-GB"])).toBe("en");
  });

  it("follows the order of preference", () => {
    expect(pick(["fr-FR", "de-DE", "en-US"])).toBe("de");
  });

  it("falls back to English", () => {
    expect(pick(["fr-FR"])).toBe("en");
    expect(pick(["ar-EG"])).toBe("en");
    expect(pick([])).toBe("en");
  });
});

describe("directionOf", () => {
  it.each([
    ["en", "ltr"],
    ["de-DE", "ltr"],
    ["ar", "rtl"],
    ["ar-XB", "rtl"],
    ["he-IL", "rtl"],
    ["fa", "rtl"],
  ] as const)("%s is %s", (tag, expected) => {
    expect(directionOf(tag)).toBe(expected);
  });
});
