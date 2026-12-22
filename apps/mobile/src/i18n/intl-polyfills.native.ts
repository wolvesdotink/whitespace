// Hermes may ship without a complete Intl.PluralRules and has no
// Intl.DisplayNames, which names languages. Each polyfill installs itself only
// when the built-in one is missing or wrong, and carries the locales we ship. Add a line here when you add a locale.
import "@formatjs/intl-displaynames/polyfill.js";
import "@formatjs/intl-displaynames/locale-data/de.js";
import "@formatjs/intl-displaynames/locale-data/en.js";
import "@formatjs/intl-pluralrules/polyfill.js";
import "@formatjs/intl-pluralrules/locale-data/de.js";
import "@formatjs/intl-pluralrules/locale-data/en.js";
