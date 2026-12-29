import type { MessageId } from "@whitespace/i18n";
import { Text } from "@whitespace/ui";
import { type ReactNode, useEffect } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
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
  children,
}: {
  list: PagedList<T, unknown>;
  words: DecisionsWords;
  testID: string;
  /** What cannot wait until the person read the page. */
  first?: ReactNode;
  /** What the person can do about the whole list, above it. */
  action?: ReactNode;
  /** One panel for each entry. */
  children: (entry: T) => ReactNode;
}) {
  const intl = useIntl();
  const leave = useLeave("/account");
  useEffect(() => {
    void list.refresh();
  }, [list]);
  return (
    <ActionScreen testID={testID} back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: words.title })}
      </Text>
      {first}
      <Text>{intl.formatMessage({ id: words.intro })}</Text>
      {words.note !== undefined && <Text>{intl.formatMessage({ id: words.note })}</Text>}
      {action}
      <PagedEntries list={list} words={words} testID={testID}>
        {children}
      </PagedEntries>
    </ActionScreen>
  );
}
