// The messages of the admin app (apps/admin). They live apart from the app
// people post with, which never imports this file, so its bundle does not
// carry them. This file declares no message ids for react-intl: the admin
// app checks its ids through `AdminMessageId` itself.

import de from "../messages/admin/de.json";
import en from "../messages/admin/en.json";
import type { Locale } from "./locale";

export { DEFAULT_LOCALE, type Locale, resolveLocale, SUPPORTED_LOCALES } from "./locale";

/** English is the source language. Its keys define every message id of the admin app. */
export type AdminMessageId = keyof typeof en;

/** The admin app's catalogues by locale. A missing key in a translation is a type error here. */
export const ADMIN_MESSAGES: Record<Locale, Record<AdminMessageId, string>> = { en, de };
