import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { dayOf } from "../i18n/when";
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
  madeAt,
  children,
}: {
  list: PagedList<T, unknown>;
  words: EntriesWords;
  testID: string;
  /**
   * When an entry was made, in seconds since the Unix epoch. With it, the
   * entries of a day stand as rows on one panel under the name of the day.
   */
  madeAt?: (entry: T) => number;
  /** One panel for each entry. */
  children: (entry: T) => ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { first, items, more, refreshing } = useSnapshot(list);
  const { showMore, rowRef } = useShowMore(list);
  const row = (entry: T) => (
    <View key={entry.id} ref={rowRef(entry.id)} tabIndex={-1}>
      {children(entry)}
    </View>
  );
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
      {madeAt === undefined
        ? items.map(row)
        : daysOf(items, (entry) => dayOf(madeAt(entry), intl)).map(({ day, entries }) => (
            <View key={day} style={{ gap: theme.space.sm }}>
              <View style={{ paddingHorizontal: theme.space.lg }}>
                <Text variant="caption" tone="muted" level={2}>
                  {day}
                </Text>
              </View>
              <Panel gap="lg" padding="lg">
                {entries.map(row)}
              </Panel>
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

/** The entries by the name of their day, in the order they came. */
function daysOf<T>(items: readonly T[], nameOf: (entry: T) => string) {
  const days: { readonly day: string; readonly entries: T[] }[] = [];
  for (const entry of items) {
    const day = nameOf(entry);
    const last = days.at(-1);
    if (last?.day === day) last.entries.push(entry);
    else days.push({ day, entries: [entry] });
  }
  return days;
}
