// Hermes may ship without a complete Intl.PluralRules. The polyfill installs
// itself only when the built-in one is missing or wrong, and it carries plural
// rules for the locales we ship. Add a line here when you add a locale.
import "@formatjs/intl-pluralrules/polyfill.js";
import "@formatjs/intl-pluralrules/locale-data/de.js";
import "@formatjs/intl-pluralrules/locale-data/en.js";
