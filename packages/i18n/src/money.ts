import type { IntlShape } from "react-intl";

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
