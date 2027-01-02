// The web app loads the language it shows, and another one when the browser's
// preferred languages change.
import type { Locale, Messages } from "@whitespace/i18n";
import { useEffect, useState } from "react";

export interface Words {
  readonly locale: Locale;
  readonly messages: Messages;
}

const LANGUAGES: Record<Locale, () => Promise<{ default: Messages }>> = {
  en: () => import("@whitespace/i18n/en"),
  de: () => import("@whitespace/i18n/de"),
};

/** The app has no words at all, so only those of `START_MESSAGES` can say so. */
export class NoWords extends Error {
  override name = "NoWords";
}

/** Loads `locale`. Metro's loader asks for a script once, and again after it failed. */
export async function loadWords(locale: Locale): Promise<Words> {
  const { default: messages } = await LANGUAGES[locale]();
  return { locale, messages };
}

/**
 * The words of `locale`, or `null` until the first ones are here. While another
 * language loads, and for as long as it cannot, the answer stays the one before.
 * Throws `NoWords` if the first language did not arrive.
 */
export function useWords(locale: Locale): Words | null {
  const [words, setWords] = useState<Words | NoWords | null>(null);
  useEffect(() => {
    let live = true;
    const start = () => {
      loadWords(locale).then(
        (loaded) => live && setWords(loaded),
        (cause: unknown) => {
          if (!live) return;
          setWords((now) => now ?? new NoWords(undefined, { cause }));
          addEventListener("online", start, { once: true });
        },
      );
    };
    start();
    return () => {
      live = false;
      removeEventListener("online", start);
    };
  }, [locale]);
  if (words instanceof NoWords) throw words;
  return words;
}
