import type { IntlShape } from "react-intl";
import de from "../messages/de.json";
import en from "../messages/en.json";
import phoneDe from "../messages/phone/de.json";
import phoneEn from "../messages/phone/en.json";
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

/** English is the source language. Its keys define every valid message id. */
export type MessageId = keyof typeof en | keyof typeof phoneEn;

export type Messages = Record<MessageId, string>;

/** Message catalogues by locale. A missing key in a translation is a type error here. */
export const MESSAGES: Record<Locale, Messages> = {
  en: { ...en, ...phoneEn },
  de: { ...de, ...phoneDe },
};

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
