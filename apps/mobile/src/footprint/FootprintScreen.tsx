import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { memo, type Ref, useEffect, useMemo, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import type { FocusTarget } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { formatDay, formatMoney } from "../costs/format";
import type { CostStore } from "../costs/store";
import { OWN_COMPUTER_OPEN } from "../node/open";
import { NodeHealth } from "../node/PhotoComputer";
import { useShowMore } from "../page/useShowMore";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import { PagedList, type PageReader } from "../state/pagedList";
import { averageBytes, daysBetween, formatBytes, monthlyCost } from "./format";
import type { UsageDay } from "./store";

/**
 * The account's usage per day, with a sum for the days shown and an estimate
 * of what they cost, at the prices that `costs` holds. Signed in only: the
 * hub serves a person's usage only to that person.
 */
export function FootprintScreen({
  read,
  readNode,
  costs,
}: {
  read: PageReader<UsageDay>;
  readNode: AccountApi["readNode"];
  costs: CostStore;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave("/account");
  const [list] = useState(() => new PagedList<UsageDay>(read));
  const { first, items: days, more } = useSnapshot(list);
  const { showMore, rowRef } = useShowMore(list);
  useEffect(() => {
    void list.load();
  }, [list]);
  const summary = useMemo(() => summaryOf(days, intl), [days, intl]);

  const retry = (problem: Problem, onPress: () => void) => tryAgain(intl, problem, onPress);

  return (
    <ActionScreen testID="footprint" back={leave}>
      <Text variant="title" level={1} role="heading">
        {intl.formatMessage({ id: "footprint.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "footprint.intro" })}</Text>
      <Text tone="muted">{intl.formatMessage({ id: "footprint.storageNote" })}</Text>
      <Text tone="muted">{intl.formatMessage({ id: "footprint.explain" })}</Text>
      {OWN_COMPUTER_OPEN && <OwnComputer read={readNode} />}
      {summary !== null && (
        <Panel gap="lg" testID="footprint-summary">
          <Text variant="title" level={2}>
            {summary.heading}
          </Text>
          <Text>
            {intl.formatMessage({ id: "footprint.summaryStorage" }, { size: summary.stored })}
          </Text>
          <Text>
            {intl.formatMessage({ id: "footprint.summaryServed" }, { size: summary.served })}
          </Text>
          <Text tone="muted">{intl.formatMessage({ id: "footprint.summaryUpdates" })}</Text>
          <Estimate costs={costs} {...summary.usage} />
        </Panel>
      )}
      {(first.kind === "idle" || first.kind === "loading") && (
        <Text tone="muted">{intl.formatMessage({ id: "footprint.loading" })}</Text>
      )}
      {first.kind === "error" && (
        <ProblemNotice
          problem={first.problem}
          action={retry(first.problem, () => void list.retry())}
          testID="footprint-error"
        />
      )}
      {first.kind === "ready" && days.length === 0 && (
        <Panel gap="md">
          <Text>{intl.formatMessage({ id: "footprint.empty" })}</Text>
        </Panel>
      )}
      {days.length > 0 && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "footprint.rule" })}
        </Text>
      )}
      {days.length > 0 && (
        <View role="list" testID="footprint-days" style={{ gap: theme.space.md }}>
          {days.map((day) => (
            <DayRow key={day.id} ref={rowRef(day.id)} day={day} />
          ))}
        </View>
      )}
      {more.kind === "idle" && (
        <PillButton label={intl.formatMessage({ id: "footprint.more" })} onPress={showMore} />
      )}
      {more.kind === "loading" && (
        <Text tone="muted">{intl.formatMessage({ id: "footprint.loadingMore" })}</Text>
      )}
      {more.kind === "error" && (
        <ProblemNotice problem={more.problem} action={retry(more.problem, showMore)} />
      )}
    </ActionScreen>
  );
}

/** "Try again" with `onPress`, where another try can get another answer. */
function tryAgain(intl: IntlShape, { kind }: Problem, onPress: () => void) {
  return kind === "refused" || kind === "footprint_unreadable" || kind === "costs_unreadable"
    ? undefined
    : { label: intl.formatMessage({ id: "common.tryAgain" }), onPress };
}

/**
 * What the usage shown would cost the platform in a month, said to be an
 * estimate and what it is made of. The prices are public, from the read of
 * the cost page, which names no account.
 */
function Estimate({
  costs,
  byteSeconds,
  served,
  days,
}: {
  costs: CostStore;
  byteSeconds: bigint;
  served: bigint;
  days: number;
}) {
  const intl = useIntl();
  const { first, prices } = useSnapshot(costs);
  useEffect(() => void costs.load(), [costs]);
  if (prices === null) {
    if (first.kind === "error") {
      return (
        <ProblemNotice
          problem={first.problem}
          action={tryAgain(intl, first.problem, () => void costs.retry())}
        />
      );
    }
    return first.kind === "ready" ? (
      <Text tone="muted">{intl.formatMessage({ id: "footprint.noPrices" })}</Text>
    ) : null;
  }
  const { amount, under } = monthlyCost(byteSeconds, served, days, prices);
  return (
    <>
      <Text>
        {intl.formatMessage(
          { id: under ? "footprint.estimateUnder" : "footprint.estimate" },
          { amount: formatMoney(intl.locale, amount) },
        )}
      </Text>
      <Text tone="muted">
        {intl.formatMessage(
          { id: "footprint.estimateWhat" },
          {
            stored: formatMoney(intl.locale, prices.storedGbMonth),
            served: formatMoney(intl.locale, prices.servedGb),
          },
        )}
      </Text>
      {OWN_COMPUTER_OPEN && (
        <Text tone="muted">{intl.formatMessage({ id: "footprint.saving" })}</Text>
      )}
    </>
  );
}

/**
 * That the numbers leave out what lies on the person's own computer, if one
 * is connected: the hub meters its own storage only.
 */
function OwnComputer({ read }: { read: AccountApi["readNode"] }) {
  const intl = useIntl();
  const [answer, setAnswer] = useState<Awaited<ReturnType<typeof read>>>();
  useEffect(() => void read().then(setAnswer), [read]);
  if (answer?.ok === false) return <ProblemNotice problem={answer.problem} />;
  const node = answer?.value ?? null;
  if (node === null) return null;
  return (
    <Panel gap="md" testID="footprint-computer">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "computer.yours" })}
      </Text>
      <Text selectable>{node.base_url}</Text>
      <NodeHealth node={node} />
      <Text>{intl.formatMessage({ id: "computer.footprint" })}</Text>
    </Panel>
  );
}

/**
 * One day, as one sentence for a screen reader. The item is the list's own
 * child, so a screen reader counts it, and it is what takes focus after
 * "Show more". It renders again only when its own props change, not with
 * every further page.
 */
const DayRow = memo(function DayRow({
  day,
  ref,
}: {
  day: UsageDay;
  ref: Ref<FocusTarget> | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const stored = formatBytes(intl, averageBytes(day.storedByteSeconds));
  const served = formatBytes(intl, day.servedBytes);
  const label = formatDay(intl, day.day);
  return (
    <View
      ref={ref}
      tabIndex={-1}
      testID={`footprint-day-${day.id}`}
      role="listitem"
      accessible
      accessibilityLabel={intl.formatMessage(
        { id: "footprint.day" },
        { day: label, stored, served },
      )}
    >
      <Panel gap="sm">
        <Text variant="label">{label}</Text>
        <View
          style={{ flexDirection: "row", justifyContent: "space-between", gap: theme.space.md }}
        >
          <Text>{intl.formatMessage({ id: "footprint.stored" }, { size: stored })}</Text>
          <Text>{intl.formatMessage({ id: "footprint.served" }, { size: served })}</Text>
        </View>
      </Panel>
    </View>
  );
});

/**
 * The sum of the days shown, newest first. Days the hub left out between
 * the oldest and the newest count as days with nothing stored.
 */
function summaryOf(days: readonly UsageDay[], intl: IntlShape) {
  const newest = days[0];
  const oldest = days.at(-1);
  if (newest === undefined || oldest === undefined) return null;
  const from = formatDay(intl, oldest.day);
  const byteSeconds = days.reduce((sum, day) => sum + day.storedByteSeconds, 0n);
  const served = days.reduce((sum, day) => sum + day.servedBytes, 0n);
  const length = daysBetween(oldest.day, newest.day);
  return {
    heading:
      oldest === newest
        ? from
        : intl.formatMessage(
            { id: "footprint.summaryTitle" },
            { from, to: formatDay(intl, newest.day) },
          ),
    stored: formatBytes(intl, averageBytes(byteSeconds, length)),
    served: formatBytes(intl, served),
    usage: { byteSeconds, served, days: length },
  };
}
