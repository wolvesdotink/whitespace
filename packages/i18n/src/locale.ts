// The locales the apps ship and how a device's preferred languages pick one.
// The app people post with and the admin app share these; each has its own
// messages (`index.ts` and `admin.ts`).

/**
 * Locales we ship to users. A locale belongs here only when every message is
 * translated. Each one needs a file in `messages/` with exactly the keys of
 * `en.json`.
 */
export const SUPPORTED_LOCALES = ["en", "de"] as const;

export type Locale = (typeof SUPPORTED_LOCALES)[number];

export const DEFAULT_LOCALE: Locale = "en";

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

/**
 * The tag whose region decides how dates and numbers read in `locale`: the
 * first of `preferred` in its language, if that names a region, such as
 * `en-GB` for `en`, written as BCP 47 does. Any other form of tag is left
 * out, since `Intl` throws on one that a system made up.
 */
export function regionalLocale(preferred: readonly string[], locale: string): string {
  const first = preferred.find((tag) => languageOf(tag) === languageOf(locale));
  const region = first?.match(/^[a-z]{2,3}-([a-z]{2}|\d{3})$/i)?.[1];
  return region === undefined ? locale : `${languageOf(locale)}-${region.toUpperCase()}`;
}
