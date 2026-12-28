// The admin app's translation layer: react-intl over the admin messages of
// @whitespace/i18n, in the browser's preferred language.

import {
  ADMIN_MESSAGES,
  type AdminMessageId,
  DEFAULT_LOCALE,
  resolveLocale,
  SUPPORTED_LOCALES,
} from "@whitespace/i18n/admin";
import { OwnWords } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useMemo } from "react";
import { IntlProvider, useIntl } from "react-intl";

export const localeNow = () =>
  resolveLocale(navigator.languages ?? [], SUPPORTED_LOCALES, DEFAULT_LOCALE);

export function AdminIntl({ children }: { children: ReactNode }) {
  const locale = localeNow();
  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);
  const own = useMemo(() => new Set(Object.values(ADMIN_MESSAGES[locale])), [locale]);
  return (
    <IntlProvider locale={locale} defaultLocale={DEFAULT_LOCALE} messages={ADMIN_MESSAGES[locale]}>
      <OwnWords value={own}>{children}</OwnWords>
    </IntlProvider>
  );
}

/** Formats an admin message. Every text a screen shows or says comes from here. */
export function useText(): (
  id: AdminMessageId,
  values?: Record<string, string | number>,
) => string {
  const intl = useIntl();
  return useCallback((id, values) => intl.formatMessage({ id }, values), [intl]);
}
