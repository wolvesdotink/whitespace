import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text, useSurface, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { type ReactNode, useCallback, useMemo, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { type LayoutChangeEvent, Linking, View } from "react-native";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { Opener } from "../components/Opener";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { OWN_COMPUTER_OPEN } from "../node/open";
import {
  Timeline,
  type TimelineItem,
  type TimelineMore,
  type TimelineStatus,
} from "../page/Timeline";
import { useLeave } from "../people/useLeave";
import { messageOf, type Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import { formatRange, formatWattHours, inThirtyDays, lamps } from "./electricity";
import { formatDay, formatMoney, formatMonth, formatRate } from "./format";
import {
  CATEGORY_NAMES,
  type CalendarMonth,
  type Commission,
  type CostMonth,
  type Entered,
  type Hosting,
  KIND_NAMES,
  type Money,
  type MonthPayments,
  monthAt,
  monthIndex,
  type Range,
} from "./months";
import type { CostSnapshot, CostStore } from "./store";

/**
 * The platform's costs, one finished month per row, newest first, in pages
 * as the hub pages them. It is public: it reads the store it is given,
 * which sends no signature and names no account, and shows only numbers the
 * hub served. The hosting provider the operator names stands above the
 * months. On a hub that takes payments the commission rate and the
 * numbers that produced it stand above the months. A month shows its total,
 * its categories, its payments and its accounts at close; its entries and
 * corrections, per day they were entered, open on request. `support` is the
 * way to give the platform money, for whoever can.
 */
export function CostsScreen({ store, support }: { store: CostStore; support?: ReactNode }) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const snapshot = useSnapshot(store);
  const [open, setOpen] = useState<ReadonlySet<string>>(() => new Set());
  useFocusEffect(
    useCallback(() => {
      void store.load();
    }, [store]),
  );
  const toggle = useCallback((id: string) => {
    setOpen((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);
  const items = useMemo(
    () => itemsOf(snapshot.months, open, toggle, intl),
    [snapshot.months, open, toggle, intl],
  );
  const { first, commission, hosting, electricity } = snapshot;
  const empty = first.kind === "ready" && first.ledger === "empty";
  return (
    <View style={{ flex: 1 }} testID="costs">
      <Timeline
        testID="costs-timeline"
        header={
          <View style={{ gap: theme.space.md }}>
            <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
              <View style={{ flex: 1, minWidth: 0 }}>
                <Text variant="headline" level={1}>
                  {intl.formatMessage({ id: "costs.title" })}
                </Text>
              </View>
              {/* Pull to refresh does nothing on the web; this does the same everywhere. */}
              <IconButton
                icon="refresh"
                label={intl.formatMessage({ id: "costs.refresh" })}
                onPress={() => void store.refresh()}
              />
            </View>
            <Text>{intl.formatMessage({ id: "costs.intro" })}</Text>
            <Text tone="muted">{intl.formatMessage({ id: "costs.months" })}</Text>
            {!commission && <Text tone="muted">{intl.formatMessage({ id: "costs.notYet" })}</Text>}
            {support}
            {hosting && <HostingPanel hosting={hosting} />}
            {electricity && <ElectricityPanel watts={electricity.serversWatts} />}
            {commission && <CommissionPanel commission={commission} />}
            {commission && <Text tone="muted">{intl.formatMessage({ id: "costs.waits" })}</Text>}
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "costs.rule" })}
        label={intl.formatMessage({ id: "costs.title" })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          icon: "bookmark",
          title: intl.formatMessage({ id: empty ? "costs.emptyTitle" : "costs.openTitle" }),
          body: intl.formatMessage({ id: empty ? "costs.emptyBody" : "costs.openBody" }),
        }}
        status={statusOf(snapshot, store, intl)}
        more={moreOf(snapshot, store, intl)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void store.refresh() }}
      />
      <BottomBar>
        <BackButton onPress={leave} />
      </BottomBar>
    </View>
  );
}

/**
 * Another try helps unless the hub refused the request itself, or this
 * version cannot read what the hub serves: the same request gets the same
 * answer.
 */
function tryAgainHelps(problem: Problem): boolean {
  return problem.kind !== "refused" && problem.kind !== "costs_unreadable";
}

function statusOf(snapshot: CostSnapshot, store: CostStore, intl: IntlShape): TimelineStatus {
  const { first } = snapshot;
  switch (first.kind) {
    case "idle":
    case "loading":
      return { kind: "loading", label: intl.formatMessage({ id: "costs.loading" }) };
    case "ready":
      return { kind: "ready" };
    case "error": {
      const { id, values } = messageOf(first.problem);
      return {
        kind: "error",
        message: intl.formatMessage({ id }, values),
        ...(tryAgainHelps(first.problem) && {
          retry: {
            label: intl.formatMessage({ id: "common.tryAgain" }),
            // With months on screen, trying again is a refresh that keeps them.
            onPress: () => void (snapshot.months.length > 0 ? store.refresh() : store.retry()),
          },
        }),
      };
    }
  }
}

function moreOf(snapshot: CostSnapshot, store: CostStore, intl: IntlShape): TimelineMore {
  const { more } = snapshot;
  switch (more.kind) {
    case "end":
      return { kind: "end" };
    case "loading":
      return { kind: "loading", label: intl.formatMessage({ id: "costs.loadingMore" }) };
    case "error": {
      const { id, values } = messageOf(more.problem);
      return {
        kind: "error",
        message: intl.formatMessage({ id }, values),
        ...(tryAgainHelps(more.problem) && {
          retry: {
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void store.loadMore(),
            disabled: snapshot.refreshing,
          },
        }),
      };
    }
    case "idle":
      return {
        kind: "idle",
        load: {
          label: intl.formatMessage({ id: "costs.loadMore" }),
          onPress: () => void store.loadMore(),
          // A refresh replaces the next page's month, so the next page waits for it.
          disabled: snapshot.refreshing,
        },
      };
  }
}

/**
 * The months as rows, with a line between two months that are not next to
 * each other: the hub leaves out a month nobody entered costs for, and the
 * line says so, so the gap does not read as a month that cost nothing.
 */
function itemsOf(
  months: readonly CostMonth[],
  open: ReadonlySet<string>,
  toggle: (id: string) => void,
  intl: IntlShape,
): TimelineItem[] {
  const items: TimelineItem[] = [];
  months.forEach((month, at) => {
    const newer = months[at - 1];
    if (newer !== undefined) {
      const missing = monthIndex(newer.month) - monthIndex(month.month) - 1;
      if (missing > 0) {
        const from = formatMonth(intl, monthAt(monthIndex(month.month) + 1));
        const to = formatMonth(intl, monthAt(monthIndex(newer.month) - 1));
        items.push({
          id: `gap-${month.id}`,
          kind: "row",
          row: (
            <Gap>
              {missing === 1
                ? intl.formatMessage({ id: "costs.gapOne" }, { month: from })
                : intl.formatMessage({ id: "costs.gapMany" }, { from, to })}
            </Gap>
          ),
        });
      }
    }
    items.push({
      id: month.id,
      kind: "row",
      row: <MonthPanel month={month} open={open.has(month.id)} onToggle={() => toggle(month.id)} />,
    });
  });
  return items;
}

function Gap({ children }: { children: string }) {
  const theme = useTheme();
  return (
    <View style={{ paddingHorizontal: theme.space.xl, paddingVertical: theme.space.sm }}>
      <Text variant="caption" tone="muted">
        {children}
      </Text>
    </View>
  );
}

/** A line between parts of a panel, in the hairline of the surface it lies on. */
function Hairline() {
  const theme = useTheme();
  const surface = useSurface();
  return <View style={{ height: theme.borderWidth.thin, backgroundColor: surface.hairline }} />;
}

/** Who runs the servers, and that provider's own statement on its energy, which is no claim of ours. */
function HostingPanel({ hosting }: { hosting: Hosting }) {
  const intl = useIntl();
  const provider = isolate(hosting.provider);
  const { energyStatement } = hosting;
  return (
    <Panel gap="lg" testID="cost-hosting">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "costs.hosting" }, { provider })}
      </Text>
      <Text>{intl.formatMessage({ id: "costs.hostingEnergy" }, { provider })}</Text>
      <PillButton
        role="link"
        href={energyStatement}
        onPress={() => void Linking.openURL(energyStatement).catch(() => undefined)}
        label={intl.formatMessage({ id: "costs.hostingOpen" }, { provider })}
      />
    </Panel>
  );
}

/** How much electricity all servers take, as the operator works it out, and what that leaves out. */
function ElectricityPanel({ watts }: { watts: Range }) {
  const intl = useIntl();
  return (
    <Panel gap="lg" testID="cost-electricity">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "costs.electricity" })}
      </Text>
      <Text>
        {intl.formatMessage({ id: "costs.electricityWatts" }, { range: formatRange(intl, watts) })}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: "costs.electricityLamps" },
          { range: formatRange(intl, lamps(watts)), most: lamps(watts).high },
        )}
      </Text>
      <Text tone="muted">
        {intl.formatMessage(
          { id: "costs.electricityMonth" },
          { range: formatWattHours(intl, inThirtyDays(watts)) },
        )}
      </Text>
      <Opener label={intl.formatMessage({ id: "electricity.how" })}>
        <Text tone="muted">{intl.formatMessage({ id: "costs.electricityHow" })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: "costs.electricityLeftOut" })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: "costs.electricityCo2" })}</Text>
      </Opener>
    </Panel>
  );
}

/** `amount` with the other sign, for a list whose other rows go the other way. */
const less = (amount: Money): Money => ({ ...amount, minor: -amount.minor });

/**
 * The commission rate, the numbers of the quarter that produced it, and when
 * the next one can come. The first four rows add up to the fifth, and that
 * over the volume is the rate.
 */
function CommissionPanel({ commission }: { commission: Commission }) {
  const intl = useIntl();
  const { calculation, next, reserveMonths } = commission;
  const rate = formatRate(intl, commission.rate);
  const ceiling = formatRate(intl, commission.ceiling);
  const quarter = (first: CalendarMonth) => ({
    from: formatMonth(intl, first),
    to: formatMonth(intl, monthAt(monthIndex(first) + 2)),
  });
  const row = (id: MessageId, amount: Money, values?: Record<string, number>) => (
    <Row
      name={intl.formatMessage({ id }, values)}
      amount={formatMoney(intl.locale, amount)}
      listItem={false}
    />
  );
  return (
    <Panel gap="lg" testID="cost-commission">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "costs.rate" }, { rate })}
      </Text>
      <Text>{intl.formatMessage({ id: "costs.rateWhat" }, { ceiling })}</Text>
      {calculation === null ? (
        <Text>{intl.formatMessage({ id: "costs.rateStart" })}</Text>
      ) : (
        <>
          <Text>
            {intl.formatMessage(
              { id: "costs.rateSince" },
              { day: formatDay(intl, calculation.since), ...quarter(calculation.quarter) },
            )}
          </Text>
          <View>
            {row("costs.rateCosts", calculation.costs)}
            {row("costs.borne", calculation.borne)}
            {row(
              calculation.topUp.minor < 0n ? "costs.reserveOver" : "costs.reserveMissing",
              calculation.topUp,
            )}
            {row("costs.support", less(calculation.support))}
            {row("costs.rateNeeded", calculation.needed)}
            {row("costs.rateVolume", calculation.volume)}
          </View>
          <Text>{intl.formatMessage({ id: rateWords(commission) }, { rate, ceiling })}</Text>
          <Hairline />
          <Text>{intl.formatMessage({ id: "costs.reserveWhat" })}</Text>
          <View>
            {row("costs.reserve", calculation.reserve)}
            {row("costs.reserveTarget", calculation.reserveTarget, { months: reserveMonths })}
            {row("costs.founders", calculation.founders)}
            {calculation.lateCosts.minor !== 0n && row("costs.lateCosts", calculation.lateCosts)}
          </View>
        </>
      )}
      <Text>
        {next === null
          ? intl.formatMessage({ id: "costs.rateFirst" })
          : intl.formatMessage(
              { id: next.rate === null ? "costs.rateNext" : "costs.rateNextSet" },
              {
                day: formatDay(intl, next.from),
                rate: formatRate(intl, next.rate ?? 0),
                ...quarter(next.quarter),
              },
            )}
      </Text>
    </Panel>
  );
}

/** How the rate follows from what is needed and the volume. */
function rateWords({ rate, ceiling, calculation }: Commission): MessageId {
  if (calculation !== null && calculation.needed.minor <= 0n) return "costs.rateZero";
  if (calculation !== null && calculation.volume.minor <= 0n) return "costs.rateNoVolume";
  return rate === ceiling ? "costs.rateCeiling" : "costs.rateShare";
}

/**
 * What came in, what went out beside the costs above, and what that leaves of
 * the month. An amount that waits says so in the amount's place, and once
 * more under the result, which leaves it out.
 */
function Payments({ payments, name }: { payments: MonthPayments; name: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const { commission, support, borne, difference } = payments;
  const rows = [
    ["costs.commission", commission],
    ["costs.support", support],
    ["costs.borne", borne && less(borne)],
  ] as const;
  const { minor } = difference;
  const words = minor === 0n ? "costs.even" : minor > 0n ? "costs.left" : "costs.short";
  const amount = formatMoney(intl.locale, minor < 0n ? less(difference) : difference);
  const title = intl.formatMessage({ id: "costs.payments" }, { month: name });
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text variant="label" level={3}>
        {title}
      </Text>
      <View role="list" aria-label={title}>
        {rows.map(([id, value]) => (
          <Row
            key={id}
            name={intl.formatMessage({ id })}
            {...(value === null
              ? { detail: intl.formatMessage({ id: "costs.waiting" }) }
              : { amount: formatMoney(intl.locale, value) })}
          />
        ))}
      </View>
      <Text>{intl.formatMessage({ id: words }, { amount })}</Text>
      {rows.some(([, value]) => value === null) && (
        <Text>{intl.formatMessage({ id: "costs.withoutWaiting" })}</Text>
      )}
    </View>
  );
}

/**
 * A month: its total as the heading, then its categories, payments and
 * accounts, and on request what was entered when.
 */
function MonthPanel({
  month,
  open,
  onToggle,
}: {
  month: CostMonth;
  open: boolean;
  onToggle: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const money = (amount: CostMonth["cost"]) => formatMoney(intl.locale, amount);
  const name = formatMonth(intl, month.month);
  const toggleMessages = NAMED_LABELS[open ? "hideEntries" : "showEntries"];
  // React Native's types do not name `aria-level`, which react-native-web
  // reads to make the heading an `h2`.
  const level: Record<string, unknown> = { "aria-level": 2 };
  const [heading, onHeading] = useWidth();
  return (
    <Panel gap="lg" testID={`cost-month-${month.id}`}>
      <View
        role="heading"
        // One element: a screen reader reads the month and its total together.
        accessible
        {...level}
        onLayout={onHeading}
        style={{ flexDirection: "row", flexWrap: "wrap", columnGap: theme.space.lg }}
      >
        <Text variant="title">{name}</Text>
        <Amount text={money(month.cost)} variant="title" column={heading} />
      </View>
      <View
        role="list"
        aria-label={intl.formatMessage({ id: "costs.categories" }, { month: name })}
      >
        {month.categories.map((row) => (
          <Row
            key={row.category}
            name={intl.formatMessage({ id: CATEGORY_NAMES[row.category] })}
            amount={money(row.amount)}
          />
        ))}
      </View>
      {month.payments && <Payments payments={month.payments} name={name} />}
      <Hairline />
      <View style={{ gap: theme.space.xs }}>
        {month.accounts === null ? (
          // Said in every month the hub did not close, so it stays quiet.
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "costs.notCounted" })}
          </Text>
        ) : (
          <>
            <Text>{accountsLine(month.accounts, intl)}</Text>
            {month.accounts.perAccount !== null && (
              <Row
                listItem={false}
                name={intl.formatMessage({ id: "costs.perAccount" })}
                amount={money(month.accounts.perAccount)}
              />
            )}
            {OWN_COMPUTER_OPEN && month.accounts.nodeShare !== null && (
              <Text>
                {intl.formatMessage(
                  { id: "costs.nodeShare" },
                  { share: formatRate(intl, month.accounts.nodeShare) },
                )}
              </Text>
            )}
          </>
        )}
        <Text variant="caption" tone="muted">
          {intl.formatMessage(
            { id: "costs.lastEntered" },
            { day: formatDay(intl, month.lastEnteredOn) },
          )}
        </Text>
      </View>
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={intl.formatMessage({ id: toggleMessages.label })}
          // A screen reader hears which month the entries are of.
          name={intl.formatMessage({ id: toggleMessages.name }, { month: name })}
          onPress={onToggle}
          expanded={open}
        />
      </View>
      {open && <EnteredList month={month} name={name} />}
    </Panel>
  );
}

/** "1,200 accounts when the month closed, counted on …", or that there were none. */
function accountsLine(accounts: NonNullable<CostMonth["accounts"]>, intl: IntlShape): string {
  const values = {
    accounts: accounts.atClose,
    day: formatDay(intl, accounts.countedOn),
  };
  return intl.formatMessage(
    { id: accounts.perAccount === null ? "costs.accountsNone" : "costs.accounts" },
    values,
  );
}

/** What was entered on each day, oldest day first, as the hub lists it. */
function EnteredList({ month, name }: { month: CostMonth; name: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const days: { key: string; rows: Entered[] }[] = [];
  for (const row of month.entered) {
    const key = `${row.on.year}-${row.on.month}-${row.on.day}`;
    const last = days.at(-1);
    if (last?.key === key) last.rows.push(row);
    else days.push({ key, rows: [row] });
  }
  return (
    <View style={{ gap: theme.space.lg }} testID={`cost-entered-${month.id}`}>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "costs.enteredIntro" })}
      </Text>
      {days.map(({ key, rows }) => {
        const [day] = rows;
        if (day === undefined) return null;
        const on = formatDay(intl, day.on);
        return (
          <View key={key} style={{ gap: theme.space.sm }}>
            <Text variant="label" level={3}>
              {intl.formatMessage({ id: "costs.enteredOn" }, { day: on })}
            </Text>
            <View
              role="list"
              aria-label={intl.formatMessage({ id: "costs.enteredList" }, { day: on, month: name })}
            >
              {rows.map((row) => (
                <Row
                  key={`${row.category}-${row.kind}`}
                  name={intl.formatMessage({ id: CATEGORY_NAMES[row.category] })}
                  detail={intl.formatMessage(
                    { id: KIND_NAMES[row.kind] },
                    { entries: row.entries },
                  )}
                  amount={formatMoney(intl.locale, row.amount)}
                />
              ))}
            </View>
          </View>
        );
      })}
    </View>
  );
}

/** The width a view was laid out at, or null before its first layout. */
function useWidth(): [number | null, (event: LayoutChangeEvent) => void] {
  const [width, setWidth] = useState<number | null>(null);
  const onLayout = useCallback((event: LayoutChangeEvent) => {
    setWidth(event.nativeEvent.layout.width);
  }, []);
  return [width, onLayout];
}

/**
 * One line of a list, or of a panel with `listItem` false: a name, an optional
 * detail under it, and its amount at the end, if there is one to show. The
 * name wraps beside the amount, and keeps at least half the line. When the two
 * do not fit, the amount moves below the name, at the line's end.
 */
export function Row({
  name,
  detail,
  amount,
  listItem = true,
}: {
  name: string;
  detail?: string;
  amount?: string;
  listItem?: boolean;
}) {
  const theme = useTheme();
  const [column, onLayout] = useWidth();
  return (
    <View
      {...(listItem && { role: "listitem" as const })}
      onLayout={onLayout}
      style={{
        flexDirection: "row",
        flexWrap: "wrap",
        alignItems: "flex-start",
        columnGap: theme.space.lg,
        paddingVertical: theme.space.xs,
      }}
    >
      {/* At least as wide as the longest word of a name: a narrow screen puts the amount below. */}
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 96, minWidth: "50%" }}>
        <Text testID="cost-name">{name}</Text>
        {detail !== undefined && (
          <Text variant="caption" tone="muted">
            {detail}
          </Text>
        )}
      </View>
      {amount !== undefined && <Amount text={amount} variant="body" column={column} />}
    </View>
  );
}

type AmountProps = {
  text: string;
  variant: "title" | "body";
  column: number | null;
};

/**
 * An amount, whole and on one line, at the end of the line of a row or a
 * heading whose width is `column`. Its box neither shrinks nor wraps, so no
 * line breaks inside it. It is set in `variant` when that fits the column,
 * else in body type, which fits a positive amount of nine digits in euros
 * at 180 wide (200 percent zoom of 360). An amount too wide even for that is
 * set smaller, in proportion to how far it overflows body type, from one
 * measurement, which can leave it up to about 13 percent smaller than the
 * largest size that fits: a smaller amount is still the amount, while one
 * cut at the column's edge, or scrolled out of view, reads as another. A fit
 * belongs to one text in one face in one column: when any of them changes,
 * the amount starts from `variant` again.
 */
function Amount(props: AmountProps) {
  const theme = useTheme();
  return <FittedAmount key={`${props.column}:${theme.fontFamily}:${props.text}`} {...props} />;
}

/**
 * The steps of `Amount` for one text, face and column, measured after
 * layout. Until its first fit the amount takes its space but is not seen,
 * so no one sees it cut; the layout that finds it fitting shows it, a
 * moment after its row. When the column changes, the old fit shows for the
 * one frame before the new column arrives, and the amount starts over.
 * Screen readers read it from the start, as opacity hides nothing from them.
 */
function FittedAmount({ text, variant, column }: AmountProps) {
  const [fit, setFit] = useState<
    { step: "variant" | "body"; fits: boolean } | { step: "scaled"; scale: number }
  >({ step: "variant", fits: false });
  // Scaled to the width it measured, the last step fits as it is drawn.
  const fits = fit.step === "scaled" || fit.fits;
  return (
    <View
      // Each step gets a new box, which reports its layout even at the same width.
      key={fit.step}
      onLayout={(event) => {
        // The column comes with the parent's first layout, and with it a new amount.
        if (fits || column === null) return;
        const { width } = event.nativeEvent.layout;
        // Half a point of slack for the rounding of layout widths.
        if (width <= column + 0.5) setFit({ step: fit.step, fits: true });
        // Body type has no letter spacing, so its width follows its size;
        // 2 percent less leaves room for the rounding of glyph widths.
        else if (fit.step === "body" || variant === "body") {
          setFit({ step: "scaled", scale: (0.98 * column) / width });
        } else setFit({ step: "body", fits: false });
      }}
      style={{ flexShrink: 0, marginStart: "auto", opacity: fits ? 1 : 0 }}
    >
      <Text
        variant={fit.step === "variant" ? variant : "body"}
        scale={fit.step === "scaled" ? fit.scale : 1}
        testID="cost-amount"
      >
        {text}
      </Text>
    </View>
  );
}
