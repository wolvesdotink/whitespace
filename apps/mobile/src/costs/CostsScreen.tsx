import { Panel, PillButton, Text, useSurface, useTheme } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { type ReactNode, useCallback, useMemo, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import {
  Timeline,
  type TimelineItem,
  type TimelineMore,
  type TimelineStatus,
} from "../page/Timeline";
import { useLeave } from "../people/useLeave";
import { messageOf } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import { formatDay, formatMoney, formatMonth } from "./format";
import type { CalendarMonth, Category, CostMonth, Entered } from "./months";
import type { CostSnapshot, CostStore } from "./store";

const CATEGORY_NAMES = {
  infrastructure: "costs.category.infrastructure",
  comment_review: "costs.category.commentReview",
  payment_fees: "costs.category.paymentFees",
  app_store_fees: "costs.category.appStoreFees",
  salaries: "costs.category.salaries",
  other: "costs.category.other",
} as const satisfies Record<Category, string>;

/**
 * The platform's costs, one finished month per row, newest first, in pages
 * as the hub pages them. It is public: it reads the store it is given,
 * which sends no signature and names no account, and shows only numbers the
 * hub served. A month shows its total, its categories and its accounts at
 * close; its entries and corrections, per day they were entered, open on
 * request.
 */
export function CostsScreen({ store }: { store: CostStore }) {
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
  const { first } = snapshot;
  const empty = first.kind === "ready" && first.ledger === "empty";
  return (
    <View style={{ flex: 1 }} testID="costs">
      <Timeline
        testID="costs-timeline"
        header={
          <View style={{ gap: theme.space.md }}>
            <Text variant="title" level={1}>
              {intl.formatMessage({ id: "costs.title" })}
            </Text>
            <Text>{intl.formatMessage({ id: "costs.intro" })}</Text>
            <Text tone="muted">{intl.formatMessage({ id: "costs.months" })}</Text>
            <Text tone="muted">{intl.formatMessage({ id: "costs.notYet" })}</Text>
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
        <PillButton label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

/** Another try helps unless the hub refused the request itself. */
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
        ...(first.problem.kind !== "refused" && {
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
        retry: {
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void store.loadMore(),
          disabled: snapshot.refreshing,
        },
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

/** A month's place in a count of months, to find the months between two rows. */
function indexOf({ year, month }: CalendarMonth): number {
  return year * 12 + month - 1;
}

function monthAt(index: number): CalendarMonth {
  return { year: Math.floor(index / 12), month: (index % 12) + 1 };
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
      const missing = indexOf(newer.month) - indexOf(month.month) - 1;
      if (missing > 0) {
        const from = formatMonth(intl, monthAt(indexOf(month.month) + 1));
        const to = formatMonth(intl, monthAt(indexOf(newer.month) - 1));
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

/** A month: its total as the heading, then its categories and accounts, and on request what was entered when. */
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
  // React Native's types do not name `aria-level`, which react-native-web
  // reads to make the heading an `h2`.
  const level: Record<string, unknown> = { "aria-level": 2 };
  return (
    <Panel gap="lg" testID={`cost-month-${month.id}`}>
      <View
        role="heading"
        // One element: a screen reader reads the month and its total together.
        accessible
        {...level}
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          justifyContent: "space-between",
          columnGap: theme.space.lg,
        }}
      >
        <Text variant="title">{name}</Text>
        <Text variant="title">{money(month.cost)}</Text>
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
      <Hairline />
      <View style={{ gap: theme.space.xs }}>
        <Text>{accountsLine(month, intl)}</Text>
        <Text variant="caption" tone="muted">
          {intl.formatMessage(
            { id: "costs.lastEntered" },
            { day: formatDay(intl, month.lastEnteredOn) },
          )}
        </Text>
      </View>
      <View style={{ flexDirection: "row" }}>
        <PillButton
          label={intl.formatMessage(
            { id: open ? "costs.hideEntered" : "costs.showEntered" },
            { month: name },
          )}
          onPress={onToggle}
          expanded={open}
        />
      </View>
      {open && <EnteredList month={month} name={name} />}
    </Panel>
  );
}

/** "1,200 accounts when the month closed … €4.49 per account", or why there is no such number. */
function accountsLine(month: CostMonth, intl: IntlShape): string {
  const { accounts } = month;
  if (accounts === null) return intl.formatMessage({ id: "costs.notCounted" });
  const values = {
    accounts: accounts.atClose,
    day: formatDay(intl, accounts.countedOn),
  };
  return accounts.perAccount === null
    ? intl.formatMessage({ id: "costs.accountsNone" }, values)
    : intl.formatMessage(
        { id: "costs.accounts" },
        { ...values, amount: formatMoney(intl.locale, accounts.perAccount) },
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
                    { id: row.kind === "cost" ? "costs.kindCost" : "costs.kindCorrection" },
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

/** One line of a list: a name, an optional detail under it, and its amount at the end. */
function Row({ name, detail, amount }: { name: string; detail?: string; amount: string }) {
  const theme = useTheme();
  const text: ReactNode = (
    <View style={{ flexShrink: 1 }}>
      <Text>{name}</Text>
      {detail !== undefined && (
        <Text variant="caption" tone="muted">
          {detail}
        </Text>
      )}
    </View>
  );
  return (
    <View
      role="listitem"
      style={{
        flexDirection: "row",
        justifyContent: "space-between",
        alignItems: "flex-start",
        gap: theme.space.lg,
        paddingVertical: theme.space.xs,
      }}
    >
      {text}
      <Text>{amount}</Text>
    </View>
  );
}
