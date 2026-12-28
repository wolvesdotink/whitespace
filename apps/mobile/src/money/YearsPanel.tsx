import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Problem } from "../session/problems";
import { euros } from "./amount";
import type { MoneyApi, ReceivedYear, ReceivingApi } from "./api";
import { useRead } from "./useRead";

const SUMS = ["received", "work", "fees", "commission", "given_back", "transferred"] as const;

/** The sums of a year that say something: agreed work only where somebody was paid for it. */
const sumsOf = ({ total }: ReceivedYear) =>
  SUMS.filter((sum) => sum !== "work" || total.work !== 0);

/** What came in each year, with a file of its months for a tax return. Nothing before money came. */
export function YearsPanel({
  money,
  account,
  saveFile,
}: {
  money: ReceivingApi;
  /** Whose money it is. */
  account: string;
  saveFile: MoneyApi["saveFile"];
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [answer, again] = useRead(money.readYears);
  const [failed, setFailed] = useState<{ year: number; problem: Problem } | null>(null);
  if (answer === null || (answer.ok && answer.value.length === 0)) return null;
  const save = async (year: ReceivedYear) => {
    setFailed(null);
    try {
      await saveFile?.({
        name: `whitespace-${year.year}.csv`,
        mediaType: "text/csv",
        bytes: new TextEncoder().encode(fileOf(intl, account, year)),
      });
    } catch {
      setFailed({ year: year.year, problem: { kind: "unexpected" } });
    }
  };
  return (
    <Panel gap="lg" testID="years">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.years.title" })}
      </Text>
      {answer.ok ? (
        <>
          <Text>{intl.formatMessage({ id: "money.years.body" })}</Text>
          {answer.value.map((year) => (
            <View
              key={year.year}
              testID={`year-${year.year}`}
              style={{ gap: theme.space.sm, alignItems: "flex-start" }}
            >
              <Text variant="label" level={3}>
                {`${year.year}`}
              </Text>
              {sumsOf(year).map((sum) => (
                <Text key={sum}>
                  {intl.formatMessage(
                    { id: "money.years.sum" },
                    {
                      what: intl.formatMessage({ id: `money.years.${sum}` }),
                      // Without the joiner a line can end between the minus and its amount.
                      amount: euros(intl, year.total[sum]).replace("-", "-\u2060"),
                    },
                  )}
                </Text>
              ))}
              {failed?.year === year.year && <ProblemNotice problem={failed.problem} />}
              {saveFile !== undefined && (
                <PillButton
                  label={intl.formatMessage({ id: "money.years.save" }, { year: `${year.year}` })}
                  onPress={() => void save(year)}
                />
              )}
            </View>
          ))}
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "money.years.counts" })}
          </Text>
        </>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
    </Panel>
  );
}

/**
 * The months of `year` as a table that spreadsheet programs open: they take
 * the decimal comma of German with semicolons, and need the mark at the start
 * to read the letters as UTF-8.
 */
function fileOf(intl: IntlShape, account: string, of: ReceivedYear): string {
  const { year, months, total } = of;
  const sums = sumsOf(of);
  const comma = intl.locale.startsWith("de");
  const amount = (cents: number) => (cents / 100).toFixed(2).replace(".", comma ? "," : ".");
  const words = (id: MessageId) => intl.formatMessage({ id });
  const rows = [
    [
      words("money.years.month"),
      ...sums.map((sum) => words(`money.years.${sum}`)),
      words("money.years.currency"),
    ],
    ...months.map(({ month, moved }) => [
      `${year}-${`${month}`.padStart(2, "0")}`,
      ...sums.map((sum) => amount(moved[sum])),
      "EUR",
    ]),
    [words("money.years.whole"), ...sums.map((sum) => amount(total[sum])), "EUR"],
    [],
    [words("money.years.account"), account],
    [words("money.years.asOf"), new Date().toISOString().slice(0, 10)],
    [words("money.years.counts")],
  ];
  const cell = (text: string) => `"${text.replaceAll('"', '""')}"`;
  return `\uFEFF${rows.map((row) => row.map(cell).join(comma ? ";" : ",")).join("\r\n")}\r\n`;
}
