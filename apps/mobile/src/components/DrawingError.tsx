import { DEFAULT_LOCALE, MESSAGES, resolveLocale, SUPPORTED_LOCALES } from "@whitespace/i18n";
import { ErrorScreen, Panel, Text } from "@whitespace/ui";
import { getLocales } from "expo-localization";
import { type ErrorBoundaryProps, router } from "expo-router";
import { Component, type ReactNode } from "react";
import { useIntl } from "react-intl";
import { Platform } from "react-native";
import { readLegalText } from "../legal/useLegalText";

/** The language of the device, or English if it cannot say. */
function localeNow() {
  try {
    const tags = getLocales().map(({ languageTag }) => languageTag);
    return resolveLocale(tags, SUPPORTED_LOCALES, DEFAULT_LOCALE);
  } catch {
    return DEFAULT_LOCALE;
  }
}

/**
 * In place of the whole app after a drawing error. "Load again" opens the
 * start screen and not the one that failed, so an error of one page does not
 * come back with it.
 */
export function RootError({ retry }: Pick<ErrorBoundaryProps, "retry">) {
  const locale = localeNow();
  const words = MESSAGES[locale];
  return (
    <ErrorScreen
      words={{
        sentence: words["drawingError.body"],
        again: words["drawingError.again"],
        contact: words["legal.contact"],
        loading: words["legal.loading"],
        noContact: words["drawingError.noContact"],
      }}
      onAgain={() => {
        // A new document also drops what this one holds in memory.
        if (Platform.OS === "web") return location.assign("/");
        router.replace("/");
        void retry();
      }}
      readContact={async () => {
        const read = await readLegalText("contact", locale);
        return read.kind === "ready" ? read.text.blocks : null;
      }}
    />
  );
}

/** Around one entry of a list. `children` draws it again, told whether it failed. */
export class EntryBoundary extends Component<
  { children: (failed: boolean) => ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override render() {
    return this.props.children(this.state.failed);
  }
}

/** What stands in the place of an entry that cannot be drawn. */
export function FailedEntry() {
  return (
    <Panel>
      <Text tone="muted">{useIntl().formatMessage({ id: "drawingError.entry" })}</Text>
    </Panel>
  );
}
