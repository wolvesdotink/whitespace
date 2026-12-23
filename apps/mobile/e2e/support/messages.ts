// The app's own sentences, so specs find what a person reads.

import { type Locale, MESSAGES, type MessageId } from "@whitespace/i18n";
import { createIntl } from "react-intl";

const intls = new Map<Locale, ReturnType<typeof createIntl>>();

/** The text of message `id` in `locale`, formatted with `values`. */
export function text(
  id: MessageId,
  values?: Record<string, string | number | Date>,
  locale: Locale = "en",
): string {
  let intl = intls.get(locale);
  if (intl === undefined) {
    // The suite's browsers say `en-GB`, whose dates the app then writes.
    intl = createIntl({
      locale: locale === "en" ? "en-GB" : locale,
      messages: { ...MESSAGES.en, ...MESSAGES[locale] },
    });
    intls.set(locale, intl);
  }
  return intl.formatMessage({ id }, values);
}
