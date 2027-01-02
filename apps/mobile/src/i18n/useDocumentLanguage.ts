import { directionOf, type Locale } from "@whitespace/i18n/locale";
import { useEffect } from "react";
import { Platform } from "react-native";

/** Says on the web page which language it shows, so that a screen reader speaks it. */
export function useDocumentLanguage(locale: Locale): void {
  useEffect(() => {
    if (Platform.OS !== "web") return;
    document.documentElement.lang = locale;
    document.documentElement.dir = directionOf(locale);
  }, [locale]);
}
