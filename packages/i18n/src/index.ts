import type { IntlShape } from "react-intl";
import de from "../messages/de.json";
import en from "../messages/en.json";

/** English is the source language. Its keys define every valid message id. */
export type MessageId = keyof typeof en;

export type Messages = Record<MessageId, string>;

/**
 * Locales we ship to users. A locale belongs here only when every message is
 * translated. Each one needs a file in `messages/` with exactly the keys of
 * `en.json`.
 */
export const SUPPORTED_LOCALES = ["en", "de"] as const;

export type Locale = (typeof SUPPORTED_LOCALES)[number];

export const DEFAULT_LOCALE: Locale = "en";

/** Message catalogues by locale. A missing key in a translation is a type error here. */
export const MESSAGES: Record<Locale, Messages> = { en, de };

export type Direction = "ltr" | "rtl";

/**
 * Languages written right to left, by ISO 639 code. The list covers more
 * languages than we ship, so a new RTL locale gets the right direction as soon
 * as it is added to `SUPPORTED_LOCALES`.
 */
const RTL_LANGUAGES = new Set([
  "ar",
  "ckb",
  "dv",
  "fa",
  "he",
  "ks",
  "ku",
  "ps",
  "sd",
  "ug",
  "ur",
  "yi",
]);

/** Returns the language subtag of a BCP 47 tag, in lower case. */
function languageOf(tag: string): string {
  return (tag.split(/[-_]/)[0] ?? "").toLowerCase();
}

/** Returns the writing direction of a BCP 47 locale tag. */
export function directionOf(tag: string): Direction {
  return RTL_LANGUAGES.has(languageOf(tag)) ? "rtl" : "ltr";
}

/**
 * Picks the first available locale from the user's preferred tags, in order.
 * An exact match wins, then a match on the language alone, so `de-AT` gets
 * `de`. Falls back to `fallback` when nothing matches.
 */
export function resolveLocale<L extends string>(
  preferred: readonly string[],
  available: readonly L[],
  fallback: L,
): L {
  const byTag = new Map(available.map((locale) => [locale.toLowerCase(), locale]));
  for (const tag of preferred) {
    const exact = byTag.get(tag.toLowerCase().replace("_", "-"));
    if (exact !== undefined) return exact;
    const language = byTag.get(languageOf(tag));
    if (language !== undefined) return language;
  }
  return fallback;
}

/** An ISO 4217 currency code such as `EUR` or `USD`. */
export type CurrencyCode = string;

/**
 * Formats a price. The currency is required, because every price on the
 * platform carries its own currency. Never infer it from the user's locale.
 */
export function formatCurrency(
  intl: Pick<IntlShape, "formatNumber">,
  amount: number,
  currency: CurrencyCode,
): string {
  if (!/^[A-Z]{3}$/.test(currency)) {
    throw new RangeError(`Not an ISO 4217 currency code: ${currency}`);
  }
  return intl.formatNumber(amount, { style: "currency", currency });
}

declare global {
  // Makes react-intl check message ids against `MessageId`, so a typo in an id
  // is a type error in every package that imports this one.
  namespace FormatjsIntl {
    interface Message {
      ids: MessageId;
    }
  }
}
