import type { MessageId } from "@whitespace/i18n";
import { Panel, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useEffect } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { RuleLine } from "../page/RuleLine";
import { useLeave } from "../people/useLeave";
import type { PagedList } from "../state/pagedList";
import type { Line } from "./sentences";

/**
 * The language of text whose language the app does not know, such as a
 * moderator's explanation or reasons: the empty value of HTML's `lang`, so
 * a screen reader does not read it as the app's language. React Native's
 * types do not name `lang`, which react-native-web passes on to the element.
 */
export const UNKNOWN_LANGUAGE: Record<string, unknown> = { lang: "" };

/** One sentence in the app's language. */
export function say(intl: IntlShape, line: Line): string {
  return intl.formatMessage({ id: line.id }, line.values);
}

/** The words of a page of decisions, or of notifications, by message id. */
export type DecisionsWords = EntriesWords & {
  readonly title: MessageId;
  readonly intro: MessageId;
  readonly note?: MessageId;
  /** What stands on the page, in full, behind this label. `intro` is then small print. */
  readonly about?: { readonly label: MessageId; readonly texts: readonly MessageId[] };
};

/**
 * A page of the account's own records, newest first, in pages: the
 * decisions about its content, its reports and its notifications. The list
 * is read again each time the page opens, and the page asks the hub at no
 * other time.
 */
export function DecisionsPage<T extends { readonly id: string }>({
  list,
  words,
  testID,
  first,
  action,
  madeAt,
  children,
}: {
  list: PagedList<T, unknown>;
  words: DecisionsWords;
  testID: string;
  /** What cannot wait until the person read the page. */
  first?: ReactNode;
  /** What the person can do about the whole list, above it. */
  action?: ReactNode;
  /** When an entry was made, which puts the entries under their days. */
  madeAt?: (entry: T) => number;
  /** One panel for each entry, or with `madeAt` one row. */
  children: (entry: T) => ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave("/account");
  useEffect(() => {
    void list.refresh();
  }, [list]);
  return (
    <ActionScreen
      testID={testID}
      back={leave}
      bar={
        <View style={{ minHeight: theme.touch.control, justifyContent: "center" }}>
          <Text variant="title" level={1}>
            {intl.formatMessage({ id: words.title })}
          </Text>
        </View>
      }
    >
      {first}
      {words.about === undefined ? (
        <Text>{intl.formatMessage({ id: words.intro })}</Text>
      ) : (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: words.intro })}
          </Text>
          <RuleLine label={intl.formatMessage({ id: words.about.label })}>
            <Panel gap="md">
              {words.about.texts.map((id) => (
                <Text key={id}>{intl.formatMessage({ id })}</Text>
              ))}
            </Panel>
          </RuleLine>
        </View>
      )}
      {words.note !== undefined && <Text>{intl.formatMessage({ id: words.note })}</Text>}
      {action}
      <PagedEntries {...{ list, words, testID }} {...(madeAt && { madeAt })}>
        {children}
      </PagedEntries>
    </ActionScreen>
  );
}
