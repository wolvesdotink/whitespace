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
