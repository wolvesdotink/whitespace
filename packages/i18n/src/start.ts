// The few messages that the app needs when no language has loaded: what it
// says when one does not arrive, and after a drawing error. The web build
// holds them in every language.
import de from "../messages/start/de.json";
import en from "../messages/start/en.json";
import type { Locale } from "./locale";

export const START_MESSAGES: Record<Locale, Record<keyof typeof en, string>> = { en, de };
