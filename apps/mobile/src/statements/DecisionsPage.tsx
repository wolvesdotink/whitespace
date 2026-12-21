import type { MessageId } from "@whitespace/i18n";
import { IconButton, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { type ReactNode, useEffect } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSnapshot } from "../state/accountStores";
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
export type DecisionsWords = {
  readonly title: MessageId;
  readonly intro: MessageId;
  readonly loading: MessageId;
  readonly empty: MessageId;
  readonly more: MessageId;
  readonly loadingMore: MessageId;
};

/**
 * A page of the account's own records, newest first, in pages: the
 * decisions about its posts and comments, its reports and its notifications. The list
 * is read again each time the page opens, and the page asks the hub at no
 * other time.
 */
export function DecisionsPage<T extends { readonly id: string }>({
  list,
  words,
  testID,
  children,
}: {
  list: PagedList<T>;
  words: DecisionsWords;
  testID: string;
  /** One panel for each entry. */
  children: (entry: T) => ReactNode;
}) {
  const intl = useIntl();
  const router = useRouter();
  const snapshot = useSnapshot(list);
  useEffect(() => {
    void list.refresh();
  }, [list]);
  const { first, items, more } = snapshot;
  return (
    <ActionScreen testID={testID}>
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={() => (router.canGoBack() ? router.back() : router.replace("/account"))}
      />
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: words.title })}
      </Text>
      <Text>{intl.formatMessage({ id: words.intro })}</Text>
      {(first.kind === "idle" || first.kind === "loading") && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loading })}
        </Text>
      )}
      {first.kind === "error" && (
        <ProblemNotice
          problem={first.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void list.refresh(),
          }}
        />
      )}
      {first.kind === "ready" && items.length === 0 && (
        <Text testID={`${testID}-empty`}>{intl.formatMessage({ id: words.empty })}</Text>
      )}
      {items.map(children)}
      {more.kind === "idle" && (
        <PillButton
          label={intl.formatMessage({ id: words.more })}
          onPress={() => void list.loadMore()}
          disabled={snapshot.refreshing}
        />
      )}
      {more.kind === "loading" && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loadingMore })}
        </Text>
      )}
      {more.kind === "error" && (
        <ProblemNotice
          problem={more.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void list.loadMore(),
            disabled: snapshot.refreshing,
          }}
        />
      )}
    </ActionScreen>
  );
}
