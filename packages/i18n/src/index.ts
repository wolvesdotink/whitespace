// All languages at once, for the phone apps and the tests. The web app loads
// one language, so its sources take only types from here, and values from
// `./locale`, `./money`, `./start` and the module of a language.
import de from "./de";
import en from "./en";
import type { Locale } from "./locale";

export {
  DEFAULT_LOCALE,
  type Direction,
  directionOf,
  type Locale,
  regionalLocale,
  resolveLocale,
  SUPPORTED_LOCALES,
} from "./locale";
export { type CurrencyCode, formatCurrency } from "./money";

/** English is the source language. Its keys define every valid message id. */
export type MessageId = keyof typeof en;

export type Messages = Record<MessageId, string>;

/** Message catalogues by locale. A missing key in a translation is a type error here. */
export const MESSAGES: Record<Locale, Messages> = { en, de };
