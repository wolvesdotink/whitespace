// The phone apps carry every language in the bundle.
import { type Locale, MESSAGES } from "@whitespace/i18n";
import type { Words } from "./words";

/** Never thrown here: the words are in the bundle. */
export class NoWords extends Error {}

/** The words of `locale`. */
export function useWords(locale: Locale): Words | null {
  return { locale, messages: MESSAGES[locale] };
}
