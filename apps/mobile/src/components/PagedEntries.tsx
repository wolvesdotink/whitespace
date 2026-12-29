import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useShowMore } from "../page/useShowMore";
import { refusesText } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import { ProblemNotice } from "./ProblemNotice";

/** What a list says while it reads, when it is empty, and on the way to its next page. */
export type EntriesWords = {
  readonly loading: MessageId;
  /** Null where something else says why nothing stands here. */
  readonly empty: MessageId | null;
  /** How the list is sorted, or null where the page says it in its own words. */
  readonly rule: MessageId | null;
  /** For a list the hub hands out in pages. */
  readonly more?: MessageId;
  readonly loadingMore?: MessageId;
};

/**
 * The entries of a list in pages, inside a screen that scrolls as a whole,
 * with the list's states and the way to its next page. It has no list role
 * and no positions, so a screen reader hears no number of entries. The
 * screen decides when the list is read.
 */
export function PagedEntries<T extends { readonly id: string }>({
  list,
  words,
  testID,
  children,
}: {
  list: PagedList<T, unknown>;
  words: EntriesWords;
  testID: string;
  /** One panel for each entry. */
  children: (entry: T) => ReactNode;
}) {
  const intl = useIntl();
  const { first, items, more, refreshing } = useSnapshot(list);
  const { showMore, rowRef } = useShowMore(list);
  return (
    <>
      {(first.kind === "idle" || first.kind === "loading") && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loading })}
        </Text>
      )}
      {first.kind === "error" && (
        <ProblemNotice
          problem={first.problem}
          {...(!refusesText(first.problem) && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void list.refresh(),
            },
          })}
        />
      )}
      {first.kind === "ready" && items.length === 0 && words.empty !== null && (
        <Text testID={`${testID}-empty`}>{intl.formatMessage({ id: words.empty })}</Text>
      )}
      {words.rule !== null && items.length > 0 && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: words.rule })}
        </Text>
      )}
      {items.map((entry) => (
        <View key={entry.id} ref={rowRef(entry.id)} tabIndex={-1}>
          {children(entry)}
        </View>
      ))}
      {more.kind === "idle" && words.more !== undefined && (
        <PillButton
          label={intl.formatMessage({ id: words.more })}
          onPress={showMore}
          disabled={refreshing}
        />
      )}
      {more.kind === "loading" && words.loadingMore !== undefined && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loadingMore })}
        </Text>
      )}
      {more.kind === "error" && (
        <ProblemNotice
          problem={more.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: showMore,
            disabled: refreshing,
          }}
        />
      )}
    </>
  );
}
