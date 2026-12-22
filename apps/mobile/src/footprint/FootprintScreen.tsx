import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useMemo } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { ScrollView, View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { formatDay } from "../costs/format";
import { useLeave } from "../people/useLeave";
import { messageOf, type Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import {
  averageBytes,
  averageOverDays,
  calendarDaysBetween,
  formatBytes,
  formatTranscoding,
} from "./format";
import type { FootprintStore, UsageDay } from "./store";

/**
 * The account's usage per day, with a sum for the days shown. Signed in
 * only: the hub serves a person's usage only to that person.
 */
export function FootprintScreen({ store }: { store: FootprintStore }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const snapshot = useSnapshot(store);
  useFocusEffect(
    useCallback(() => {
      void store.load();
    }, [store]),
  );
  const days = snapshot.days;
  const hasTranscoding = days.some((day) => day.transcodeMilliseconds > 0n);
  const summary = useMemo(() => summaryOf(days, intl), [days, intl]);
  const { first } = snapshot;
  const empty = first.kind === "ready" && first.empty;
  const loading = first.kind === "idle" || first.kind === "loading";
  const error = first.kind === "error" ? first : null;
  const moreState = snapshot.more;
  return (
    <View style={{ flex: 1 }} testID="footprint">
      <ScrollView style={{ flex: 1 }}>
        {/* Header */}
        <View style={{ gap: theme.space.md, padding: theme.space.xl }}>
          <Text variant="title" level={1}>
            {intl.formatMessage({ id: "footprint.title" })}
          </Text>
          <Text>{intl.formatMessage({ id: "footprint.intro" })}</Text>
          <Text tone="muted">{intl.formatMessage({ id: "footprint.storageNote" })}</Text>
          <Text tone="muted">{intl.formatMessage({ id: "footprint.notYet" })}</Text>
        </View>
        {/* Summary */}
        {summary !== null && (
          <Panel gap="lg" testID="footprint-summary">
            <Text variant="title" level={2}>
              {intl.formatMessage(
                { id: "footprint.summaryTitle" },
                { from: summary.from, to: summary.to },
              )}
            </Text>
            <View
              accessible
              role="listitem"
              accessibilityLabel={intl.formatMessage(
                { id: "footprint.summaryStorageLabel" },
                { size: summary.storage },
              )}
            >
              <Text>
                {intl.formatMessage({ id: "footprint.summaryStorage" }, { size: summary.storage })}
              </Text>
            </View>
            <View
              accessible
              role="listitem"
              accessibilityLabel={intl.formatMessage(
                { id: "footprint.summaryServedLabel" },
                { size: summary.served },
              )}
            >
              <Text>
                {intl.formatMessage({ id: "footprint.summaryServed" }, { size: summary.served })}
              </Text>
            </View>
            <Text tone="muted">{intl.formatMessage({ id: "footprint.summaryUpdates" })}</Text>
            <Text tone="muted">{intl.formatMessage({ id: "footprint.explain" })}</Text>
          </Panel>
        )}
        {/* Loading */}
        {loading && (
          <View style={{ padding: theme.space.xl }}>
            <Text tone="muted">{intl.formatMessage({ id: "footprint.loading" })}</Text>
          </View>
        )}
        {/* Error */}
        {error !== null && (
          <Panel gap="md">
            <Text>{problemMessage(error.problem, intl)}</Text>
            {tryAgainHelps(error.problem) && (
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  label={intl.formatMessage({ id: "common.tryAgain" })}
                  onPress={() => void store.retry()}
                />
              </View>
            )}
          </Panel>
        )}
        {/* Empty */}
        {empty && (
          <Panel gap="md">
            <Text>{intl.formatMessage({ id: "footprint.empty" })}</Text>
          </Panel>
        )}
        {/* Days */}
        {days.map((day) => (
          <DayRow key={day.day} day={day} hasTranscoding={hasTranscoding} />
        ))}
        {/* Show more */}
        {moreState.kind === "idle" && (
          <View style={{ padding: theme.space.xl }}>
            <PillButton
              label={intl.formatMessage({ id: "footprint.more" })}
              onPress={() => void store.loadMore()}
            />
          </View>
        )}
        {moreState.kind === "loading" && (
          <View style={{ padding: theme.space.xl }}>
            <Text tone="muted">{intl.formatMessage({ id: "footprint.loadingMore" })}</Text>
          </View>
        )}
        {moreState.kind === "error" && (
          <Panel gap="md">
            <Text>{problemMessage(moreState.problem, intl)}</Text>
            {tryAgainHelps(moreState.problem) && (
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  label={intl.formatMessage({ id: "common.tryAgain" })}
                  onPress={() => void store.loadMore()}
                />
              </View>
            )}
          </Panel>
        )}
      </ScrollView>
      <BottomBar>
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

function DayRow({ day, hasTranscoding }: { day: UsageDay; hasTranscoding: boolean }) {
  const intl = useIntl();
  const theme = useTheme();
  const stored = formatBytes(intl.locale, averageBytes(day.storedByteSeconds));
  const served = formatBytes(intl.locale, day.servedBytes);
  const dayLabel = formatDay(intl, dayOf(day.day));
  const sentence =
    hasTranscoding && day.transcodeMilliseconds > 0n
      ? intl.formatMessage(
          { id: "footprint.dayWithTranscoding" },
          {
            day: dayLabel,
            stored,
            served,
            transcoding: formatTranscoding(day.transcodeMilliseconds),
          },
        )
      : intl.formatMessage({ id: "footprint.day" }, { day: dayLabel, stored, served });
  return (
    <Panel gap="sm" testID={`footprint-day-${day.day}`}>
      <View accessible accessibilityLabel={sentence} role="listitem">
        <Text variant="label">{dayLabel}</Text>
        <View
          style={{ flexDirection: "row", justifyContent: "space-between", gap: theme.space.md }}
        >
          <Text>{intl.formatMessage({ id: "footprint.stored" }, { size: stored })}</Text>
          <Text>{intl.formatMessage({ id: "footprint.served" }, { size: served })}</Text>
        </View>
        {hasTranscoding && day.transcodeMilliseconds > 0n && (
          <Text>
            {intl.formatMessage(
              { id: "footprint.transcoding" },
              { time: formatTranscoding(day.transcodeMilliseconds) },
            )}
          </Text>
        )}
      </View>
    </Panel>
  );
}

type Summary = {
  from: string;
  to: string;
  storage: string;
  served: string;
};

function summaryOf(days: readonly UsageDay[], intl: IntlShape): Summary | null {
  if (days.length === 0) return null;
  const first = days[days.length - 1];
  const last = days[0];
  if (first === undefined || last === undefined) return null;
  const sumServed = days.reduce((sum, day) => sum + day.servedBytes, 0n);
  const sumAverageStorage = days.reduce(
    (sum, day) => sum + averageBytes(day.storedByteSeconds),
    0n,
  );
  const calDays = calendarDaysBetween(first.day, last.day);
  const avgStorage = averageOverDays(sumAverageStorage, calDays);
  return {
    from: formatDay(intl, dayOf(first.day)),
    to: formatDay(intl, dayOf(last.day)),
    storage: formatBytes(intl.locale, avgStorage),
    served: formatBytes(intl.locale, sumServed),
  };
}

function dayOf(text: string): { year: number; month: number; day: number } {
  return {
    year: Number(text.slice(0, 4)),
    month: Number(text.slice(5, 7)),
    day: Number(text.slice(8, 10)),
  };
}

function tryAgainHelps(problem: Problem): boolean {
  return problem.kind !== "refused" && problem.kind !== "footprint_unreadable";
}

function problemMessage(problem: Problem, intl: IntlShape): string {
  const { id, values } = messageOf(problem);
  return intl.formatMessage({ id }, values);
}
