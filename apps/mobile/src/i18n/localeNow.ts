import { DEFAULT_LOCALE, resolveLocale, SUPPORTED_LOCALES } from "@whitespace/i18n/locale";
import { getLocales } from "expo-localization";

/** The language of the device, or English if it cannot say. */
export function localeNow() {
  try {
    const tags = getLocales().map(({ languageTag }) => languageTag);
    return resolveLocale(tags, SUPPORTED_LOCALES, DEFAULT_LOCALE);
  } catch {
    return DEFAULT_LOCALE;
  }
}
