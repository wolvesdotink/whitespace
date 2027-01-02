import { START_MESSAGES } from "@whitespace/i18n/start";
import { ErrorScreen, Panel, Text } from "@whitespace/ui";
import { type ErrorBoundaryProps, router } from "expo-router";
import { Component, type ReactNode } from "react";
import { useIntl } from "react-intl";
import { Platform } from "react-native";
import { localeNow } from "../i18n/localeNow";
import { useDocumentLanguage } from "../i18n/useDocumentLanguage";
import { NoWords } from "../i18n/words";
import { readLegalText } from "../legal/useLegalText";

/**
 * In place of the whole app after a drawing error. "Load again" opens the
 * start screen and not the one that failed, so an error of one page does not
 * come back with it. The web app also shows it when its words did not arrive.
 */
export function RootError({ error, retry }: ErrorBoundaryProps) {
  const locale = localeNow();
  const words = START_MESSAGES[locale];
  const wordless = error instanceof NoWords;
  useDocumentLanguage(locale);
  return (
    <ErrorScreen
      words={{
        sentence: words[wordless ? "unavailable.coreBody" : "drawingError.body"],
        again: words["drawingError.again"],
        contact: words["legal.contact"],
        loading: words["legal.loading"],
        noContact: words["drawingError.noContact"],
      }}
      onAgain={() => {
        // No page failed, so the same one opens once the words arrive, for
        // which the loader asks again. No reload: it would lose what only this
        // document holds, such as the token of a stop link (src/stop/token.ts).
        if (wordless) return void retry();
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
