import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useMemo, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { formatDay } from "../costs/format";
import { dayOf } from "../costs/months";
import { useLeave } from "../people/useLeave";
import type { Outcome } from "../session/controller";
import { useSnapshot } from "../state/accountStores";
import { type Page, PagedList } from "../state/pagedList";
import {
  averageBytes,
  averageOverDays,
  BYTES_MESSAGE,
  calendarDaysBetween,
  formatBytes,
} from "./format";
import type { UsageDay } from "./store";

export type FootprintReader = (cursor: string | null) => Promise<Outcome<Page<UsageDay>>>;

/**
 * The account's usage per day, with a sum for the days shown. Signed in
 * only: the hub serves a person's usage only to that person.
 */
export function FootprintScreen({ read }: { read: FootprintReader }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const [list] = useState(() => new PagedList<UsageDay>(read));
  const snapshot = useSnapshot(list);

  useEffect(() => {
    void list.load();
  }, [list]);

  const days = snapshot.items;
  const summary = useMemo(() => summaryOf(days, intl), [days, intl]);
  const { first } = snapshot;
  const empty = first.kind === "ready" && days.length === 0;
  const loading = first.kind === "idle" || first.kind === "loading";
  const error = first.kind === "error" ? first : null;
  const moreState = snapshot.more;

  const focusRef = useRef<FocusTarget>(null);
  const [landing, setLanding] = useState<{ readonly id: string } | null>(null);

  useEffect(() => {
    if (landing !== null) refocus(focusRef.current);
  }, [landing]);

  const loadMore = () => {
    const before = days.length;
    void list.loadMore().then(() => {
      // A failed page keeps focus where the notice puts it.
      if (list.getSnapshot().more.kind === "error") return;
      const after = list.getSnapshot().items;
      const target = after[before] ?? after[after.length - 1];
      if (target !== undefined) setLanding({ id: target.id });
    });
  };

  const retry = () => void list.retry();

  return (
    <ActionScreen
      testID="footprint"
      actions={<PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />}
    >
      <Text variant="title" level={1} role="heading">
        {intl.formatMessage({ id: "footprint.title" })}
      </Text>
      <Explain intl={intl} />
      {summary !== null && (
        <Panel gap="lg" testID="footprint-summary">
          <Text variant="title" level={2}>
            {summary.heading}
          </Text>
          <View
            accessible
            accessibilityLabel={sizeLabel(intl, "footprint.summaryStorage", summary.storage)}
          >
            <Text>
              {intl.formatMessage({ id: "footprint.summaryStorage" }, { size: summary.storage })}
            </Text>
          </View>
          <View
            accessible
            accessibilityLabel={sizeLabel(intl, "footprint.summaryServed", summary.served)}
          >
            <Text>
              {intl.formatMessage({ id: "footprint.summaryServed" }, { size: summary.served })}
            </Text>
          </View>
          <Text tone="muted">{intl.formatMessage({ id: "footprint.summaryUpdates" })}</Text>
        </Panel>
      )}
      {loading && <Text tone="muted">{intl.formatMessage({ id: "footprint.loading" })}</Text>}
      {error !== null && (
        <ProblemNotice
          problem={error.problem}
          action={
            error.problem.kind !== "refused" && error.problem.kind !== "footprint_unreadable"
              ? { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }
              : undefined
          }
          testID="footprint-error"
        />
      )}
      {empty && (
        <Panel gap="md">
          <Text>{intl.formatMessage({ id: "footprint.empty" })}</Text>
        </Panel>
      )}
      {days.length > 0 && (
        <View role="list" testID="footprint-days" style={{ gap: theme.space.md }}>
          {days.map((day) => {
            const texts = dayTexts(intl, day);
            // The item is the list's own child, so a screen reader counts
            // it, and it is what takes focus after "Show more".
            return (
              <View
                key={day.day}
                ref={day.id === landing?.id ? focusRef : undefined}
                tabIndex={-1}
                testID={`footprint-day-${day.day}`}
                role="listitem"
                accessible
                accessibilityLabel={texts.sentence}
              >
                <DayRow texts={texts} />
              </View>
            );
          })}
        </View>
      )}
      {moreState.kind === "idle" && (
        <PillButton label={intl.formatMessage({ id: "footprint.more" })} onPress={loadMore} />
      )}
      {moreState.kind === "loading" && (
        <Text tone="muted">{intl.formatMessage({ id: "footprint.loadingMore" })}</Text>
      )}
      {moreState.kind === "error" && (
        <ProblemNotice
          problem={moreState.problem}
          action={
            moreState.problem.kind !== "refused" &&
            moreState.problem.kind !== "footprint_unreadable"
              ? { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: loadMore }
              : undefined
          }
        />
      )}
    </ActionScreen>
  );
}

function Explain({ intl }: { intl: IntlShape }) {
  return (
    <>
      <Text>{intl.formatMessage({ id: "footprint.intro" })}</Text>
      <Text tone="muted">{intl.formatMessage({ id: "footprint.storageNote" })}</Text>
      <Text tone="muted">{intl.formatMessage({ id: "footprint.explain" })}</Text>
      <Text tone="muted">{intl.formatMessage({ id: "footprint.notYet" })}</Text>
    </>
  );
}

type DayTexts = {
  readonly dayLabel: string;
  readonly stored: string;
  readonly served: string;
  /** The whole day in one sentence, for a screen reader. */
  readonly sentence: string;
};

function dayTexts(intl: IntlShape, day: UsageDay): DayTexts {
  const stored = sizeText(intl, averageBytes(day.storedByteSeconds));
  const served = sizeText(intl, day.servedBytes);
  const calDay = dayOf(day.day);
  const dayLabel = calDay !== null ? formatDay(intl, calDay) : day.day;
  const sentence = intl.formatMessage({ id: "footprint.day" }, { day: dayLabel, stored, served });
  return { dayLabel, stored, served, sentence };
}

function DayRow({ texts }: { texts: DayTexts }) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Panel gap="sm">
      <Text variant="label">{texts.dayLabel}</Text>
      <View style={{ flexDirection: "row", justifyContent: "space-between", gap: theme.space.md }}>
        <Text>{intl.formatMessage({ id: "footprint.stored" }, { size: texts.stored })}</Text>
        <Text>{intl.formatMessage({ id: "footprint.served" }, { size: texts.served })}</Text>
      </View>
    </Panel>
  );
}

function sizeText(intl: IntlShape, bytes: bigint): string {
  const result = formatBytes(intl.locale, bytes);
  if (result.formatted !== null) return result.formatted;
  return intl.formatMessage({ id: BYTES_MESSAGE }, { count: Number(result.count) });
}

function sizeLabel(intl: IntlShape, id: MessageId, size: string): string {
  return intl.formatMessage({ id }, { size });
}

type Summary = {
  heading: string;
  storage: string;
  served: string;
};

function summaryOf(days: readonly UsageDay[], intl: IntlShape): Summary | null {
  if (days.length === 0) return null;
  const first = days[days.length - 1];
  const last = days[0];
  if (first === undefined || last === undefined) return null;
  const firstDay = dayOf(first.day);
  const lastDay = dayOf(last.day);
  if (firstDay === null || lastDay === null) return null;
  const fromLabel = formatDay(intl, firstDay);
  const toLabel = formatDay(intl, lastDay);
  const heading =
    first.day === last.day
      ? fromLabel
      : intl.formatMessage({ id: "footprint.summaryTitle" }, { from: fromLabel, to: toLabel });
  const sumByteSeconds = days.reduce((sum, day) => sum + day.storedByteSeconds, 0n);
  const sumServed = days.reduce((sum, day) => sum + day.servedBytes, 0n);
  const calDays = calendarDaysBetween(first.day, last.day);
  const avgStorage = averageOverDays(sumByteSeconds, calDays);
  return {
    heading,
    storage: sizeText(intl, avgStorage),
    served: sizeText(intl, sumServed),
  };
}
