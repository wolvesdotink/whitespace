import type { AdminMessageId } from "@whitespace/i18n/admin";
import { csvOf, download, Notice, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { readsMeAgain, refusalOf } from "../staff/refusal";
import { rowsOf, TABLES, type Table } from "./books";

/** The month before the running one, by UTC as the ledger's days. */
function lastMonth(): string {
  const now = new Date();
  return new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - 1)).toISOString().slice(0, 7);
}

/** Saves the tables of a month for whoever keeps the books. The numbers go with the file and stay nowhere here. */
export function MonthBooks() {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { step, readMe, announce } = useDevice();
  const [month, setMonth] = useState(lastMonth);
  const [said, setSaid] = useState<AdminMessageId | null>(null);
  const abort = useRef(new AbortController());
  useEffect(() => {
    abort.current = new AbortController();
    return () => abort.current.abort();
  }, []);
  if (step.kind !== "signed_in") return null;
  const { client } = step;
  const loading = said === "loading";
  const save = async (table: Table) => {
    const { signal } = abort.current;
    const of = month.trim();
    if (of === "") return setSaid("payments.books.malformed");
    setSaid("loading");
    const answer = await client.monthBooks(of, signal);
    if (signal.aborted) return;
    if (!answer.ok) {
      const { error } = answer;
      if (error.kind === "problem" && error.is("malformed")) {
        return setSaid("payments.books.malformed");
      }
      if (error.kind === "problem" && error.is("month_not_over")) {
        return setSaid("payments.books.not_over");
      }
      const refusal = refusalOf(error);
      setSaid(refusal);
      if (readsMeAgain(refusal)) void readMe();
      return;
    }
    try {
      await download({
        name: `whitespace-${of}-${table}.csv`,
        mediaType: "text/csv",
        bytes: csvOf(intl.locale, rowsOf(intl, of, answer.data, table)),
      });
    } catch {
      return setSaid("payments.books.unsaved");
    }
    setSaid("payments.books.saved");
    announce("payments.books.saved");
  };
  const isWrong = said === "payments.books.malformed" || said === "payments.books.not_over";
  const isFine = loading || said === "payments.books.saved";
  return (
    <View style={{ gap: theme.space.md }}>
      <Text variant="title" level={2}>
        {t("payments.books.title")}
      </Text>
      <Text>{t("payments.books.intro")}</Text>
      <TextField
        label={t("payments.books.month")}
        hint={t("payments.books.hint")}
        {...(isWrong && { error: t(said) })}
        value={month}
        onChangeText={(text) => {
          setMonth(text);
          setSaid(null);
        }}
        disabled={loading}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
      />
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.md }}>
        {TABLES.map((table) => (
          <PillButton
            key={table}
            label={t(`payments.books.save.${table}`)}
            onPress={() => void save(table)}
            disabled={loading}
          />
        ))}
      </View>
      {said !== null &&
        !isWrong &&
        (isFine ? <Text testID="books-said">{t(said)}</Text> : <Notice text={t(said)} />)}
    </View>
  );
}
