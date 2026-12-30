import { type components, countryName, kindsOf, roundedTime } from "@whitespace/api-client";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { ProblemNotice } from "../components/ProblemNotice";
import { Row } from "../costs/CostsScreen";
import { useLeave } from "../people/useLeave";
import { CATEGORIES, isCategory } from "../report/report";
import { useYears, type Year } from "./useYears";

/** The page's parts, each with the tallies it tells of, in the order things happen. */
const PARTS = [
  ["reports", ["reports"]],
  ["decisions", ["decisions", "known_images", "measures"]],
  ["complaints", ["complaints", "complaint_decisions", "taken_back"]],
  ["reviewer", ["reviewer", "appeals", "appeal_decisions"]],
  [
    "orders",
    [
      ...(["orders", "order_countries", "order_effects", "order_answers"] as const),
      ...(["orders_ended", "content_back", "crime_reports"] as const),
    ],
  ],
] as const;

/** The tallies that show a small total too, with neither its kinds nor its time. */
const OF_ORDERS: readonly string[] = PARTS[4][1];

type Told = (typeof PARTS)[number][1][number];

/**
 * What was reported and decided in the years the operator published, one
 * year at a time. It is public: it signs nothing and names no account.
 */
export function TransparencyScreen() {
  const intl = useIntl();
  const leave = useLeave();
  const { read, retry } = useYears();
  const [chosen, setChosen] = useState<number | null>(null);
  const years = read !== null && "years" in read ? read.years : [];
  const shown = years.find(({ year }) => year === chosen) ?? years[0];
  return (
    <ActionScreen testID="transparency" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "transparency.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "transparency.intro" })}</Text>
      {read !== null && "problem" in read ? (
        <ProblemNotice
          problem={read.problem}
          action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }}
        />
      ) : (
        shown === undefined && (
          <Text aria-live="polite">
            {intl.formatMessage({ id: `transparency.${read === null ? "loading" : "none"}` })}
          </Text>
        )
      )}
      {years.length > 1 && (
        <Choices
          question={intl.formatMessage({ id: "transparency.years" })}
          testID="transparency-years"
        >
          {years.map(({ year }) => (
            <PillButton
              key={year}
              label={String(year)}
              active={year === shown?.year}
              variant={year === shown?.year ? "primary" : "soft"}
              onPress={() => setChosen(year)}
            />
          ))}
        </Choices>
      )}
      {shown !== undefined && <Numbers {...shown} />}
    </ActionScreen>
  );
}

function Numbers({ year, numbers, published_at }: Year) {
  const intl = useIntl();
  const theme = useTheme();
  const day = (at: string | number) => intl.formatDate(at, { dateStyle: "long", timeZone: "UTC" });
  const published = day(published_at * 1000);
  // Only in the first year does the reviewer's count begin later than the year.
  const late = numbers.reviewer_counted_from !== `${year}-01-01`;
  const from = day(numbers.reviewer_counted_from);
  return (
    <>
      <View style={{ gap: theme.space.sm }}>
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "transparency.year" }, { year: String(year) })}
        </Text>
        <Text>
          {intl.formatMessage(
            { id: "transparency.counted" },
            { published, from, late: late ? "yes" : "no" },
          )}
        </Text>
        <Text tone="muted">{intl.formatMessage({ id: "transparency.small" })}</Text>
      </View>
      {PARTS.filter(([part]) => part !== "orders" || numbers.orders?.total != null).map(
        ([part, tallies]) => (
          <Panel key={part} gap="lg" testID={`transparency-${part}`}>
            <Text variant="title" level={3}>
              {intl.formatMessage({ id: `transparency.part.${part}` })}
            </Text>
            <Text tone="muted">{intl.formatMessage({ id: `transparency.about.${part}` })}</Text>
            {tallies.map((told) => {
              const { [told]: tally } = numbers;
              // Their total is that of the orders. Without a country it says nothing.
              if (told === "order_countries" && kindsOf(tally?.kinds ?? {}).length === 0)
                return null;
              const since = late && told === "reviewer" ? from : null;
              return tally && <Tally key={told} told={told} tally={tally} from={since} />;
            })}
          </Panel>
        ),
      )}
      <Panel gap="lg">
        <Text variant="title" level={3}>
          {intl.formatMessage({ id: "transparency.notCounted" })}
        </Text>
        <Text>{intl.formatMessage({ id: "transparency.notCountedMeans" })}</Text>
        <View role="list" style={{ gap: theme.space.sm }}>
          {numbers.not_counted.map((what) => (
            <Text key={what} role="listitem">
              {intl.formatMessage({ id: "transparency.uncounted" }, { what })}
            </Text>
          ))}
        </View>
      </Panel>
    </>
  );
}

/** One tally in words, with the word that its kinds are left out, if they are, else its kinds. `from` is the day it counts from, if not the year's first. */
function Tally({
  told,
  tally,
  from,
}: {
  told: Told;
  tally: components["schemas"]["Tally"];
  from: string | null;
}) {
  const { total, kinds: counted, median_seconds: median } = tally;
  const intl = useIntl();
  const theme = useTheme();
  const number = total ?? 0;
  const few = total == null ? "yes" : "no";
  const words = [intl.formatMessage({ id: `transparency.said.${told}` }, { few, number })];
  const kinds = kindsOf(counted);
  if (from !== null) words.push(intl.formatMessage({ id: "transparency.from" }, { from }));
  if (median != null)
    words.push(intl.formatMessage({ id: "transparency.half" }, { told, ...roundedTime(median) }));
  if (OF_ORDERS.includes(told)) {
    // The hub shows a small number of these, and says no more of it then.
    if (number > 0 && kinds.length === 0 && told !== "content_back" && told !== "crime_reports")
      words.push(intl.formatMessage({ id: "transparency.fewOrders" }));
  } else if (number > 0 && kinds.length === 0 && told !== "taken_back") {
    words.push(intl.formatMessage({ id: "transparency.leftOut" }, { told }));
  } else if (number > 0 && (told === "complaint_decisions" || told === "appeal_decisions")) {
    // The hub shows every kind or none, so whoever adds them up learns nothing more.
    const reversed = kinds.filter(({ id }) => id.endsWith("reversed"));
    const values = { number, reversed: reversed.reduce((sum, kind) => sum + kind.number, 0) };
    words.push(intl.formatMessage({ id: `transparency.changed.${told}` }, values));
  }
  return (
    <View style={{ gap: theme.space.sm }}>
      <Text>{words.join(" ")}</Text>
      {/* The kinds of an appeal are said already. */}
      {told !== "appeals" && told !== "appeal_decisions" && kinds.length > 0 && (
        <View role="list" aria-label={words[0]}>
          {kinds.map(({ id, kind, what, number }) => {
            const word = isCategory(what)
              ? intl.formatMessage({ id: CATEGORIES[what] })
              : intl.formatMessage({ id: "transparency.reason" }, { reason: what });
            const name =
              told === "order_countries"
                ? countryName(id, intl.locale)
                : intl.formatMessage({ id: "transparency.kind" }, { kind, what: word });
            return <Row key={id} name={name} amount={intl.formatNumber(number)} />;
          })}
        </View>
      )}
    </View>
  );
}
