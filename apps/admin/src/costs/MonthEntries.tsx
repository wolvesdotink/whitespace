// The ledger's entries of one month (`GET /costs/entries`), with a button
// on each cost that starts its correction. The pages read so far go with
// the screen and reach no storage.

import type { components } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { plain } from "../moderation/words";
import { type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { noteLine } from "./entry";

interface List {
  readonly entries: readonly components["schemas"]["CostEntry"][];
  /** The `after` of the next page, or `null` after the last. */
  readonly next: string | null;
  /** The read of the page after `entries`: done, under way, or why it failed. */
  readonly read: "done" | "loading" | "costs.error.month" | Refusal;
}

/** The `nativeID` of the text that says why "Show older entries" is off. */
const LOADING = "costs-entries-loading";

const UNREAD: List = { entries: [], next: null, read: "loading" };

export function MonthEntries(props: {
  client: StaffClient;
  /** The month listed. A new object reads it again. */
  shown: { readonly month: string };
  onShow: (month: string) => void;
  /** Starts the correction of a cost. */
  onCorrect: (id: string) => void;
  /** Whether the form holds an entry that must not change now. */
  locked: boolean;
}) {
  const { client, shown, onShow, onCorrect, locked } = props;
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { readMe } = useDevice();
  const [month, setMonth] = useState(shown.month);
  const [list, setList] = useState(UNREAD);
  const abort = useRef(new AbortController());
  const end = useRef<ComponentRef<typeof View>>(null);
  // Set when an older page ends the list, so focus moves from the button
  // that goes to the sentence that says so.
  const toEnd = useRef(false);
  const readAfter = useCallback(
    async ({ entries, next }: List) => {
      const { signal } = abort.current;
      setList({ entries, next, read: "loading" });
      const answer = await client.costEntries(shown.month, next ?? undefined, signal);
      if (signal.aborted) return;
      if (answer.ok) {
        const page = answer.data;
        const all = [...entries, ...page.entries];
        toEnd.current = entries.length > 0 && page.next_after == null;
        return setList({ entries: all, next: page.next_after ?? null, read: "done" });
      }
      const { error } = answer;
      const unread = error.kind === "problem" && error.is("invalid_month");
      const read = unread ? "costs.error.month" : refusalOf(error);
      setList({ entries, next, read });
      if (readsMeAgain(read)) void readMe();
    },
    [client, shown, readMe],
  );
  useEffect(() => {
    abort.current = new AbortController();
    setMonth(shown.month);
    void readAfter(UNREAD);
    return () => abort.current.abort();
  }, [readAfter, shown]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the list is drawn
  useEffect(() => {
    if (toEnd.current) webElement(end.current)?.focus();
    toEnd.current = false;
  }, [list]);
  const loading = list.read === "loading";
  const show = () => onShow(month.trim());

  return (
    <Panel>
      <View style={{ gap: theme.space.lg }}>
        <Text variant="title" level={2}>
          {t("costs.entries_title", { month: plain(shown.month) })}
        </Text>
        <TextField
          label={t("costs.entries_month")}
          hint={t("costs.field.month_hint")}
          value={month}
          onChangeText={setMonth}
          autoCorrect={false}
          onSubmitEditing={show}
        />
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("costs.entries_show")} onPress={show} />
        </View>
        {list.entries.length > 0 && (
          <View role="list" testID="costs-entries" style={{ gap: theme.space.lg }}>
            {list.entries.map(({ id, category, note, entered_on, corrects, ...entry }) => (
              <View key={id} role="listitem" style={{ gap: theme.space.xs }}>
                <Text variant="label">{id}</Text>
                <Text>
                  {t("costs.entry", {
                    ...entry,
                    corrects: corrects ?? "",
                    category: t(`costs.cat.${category}`),
                    day: intl.formatDate(entered_on, { dateStyle: "long", timeZone: "UTC" }),
                  })}
                </Text>
                {note !== "" && <Text>{noteLine(t, plain(note))}</Text>}
                {entry.kind === "cost" && (
                  <View style={{ alignItems: "flex-start" }}>
                    <PillButton
                      label={t("costs.correct")}
                      name={`${t("costs.correct")}: ${id}`}
                      disabled={locked}
                      onPress={() => onCorrect(id)}
                    />
                  </View>
                )}
              </View>
            ))}
          </View>
        )}
        {loading && <Text nativeID={LOADING}>{t("loading")}</Text>}
        {list.read === "done" && list.entries.length === 0 && (
          <Text>{t("costs.entries_empty")}</Text>
        )}
        {/* "Show the month" reads again after a failure, and "Show older entries" the page that failed. */}
        {!loading && list.read !== "done" && <Notice text={t(list.read)} />}
        {list.next !== null && (
          <View style={{ alignItems: "flex-start" }}>
            <PillButton
              label={t("log.more")}
              onPress={() => void readAfter(list)}
              disabled={loading}
              {...(loading && { describedBy: LOADING })}
            />
          </View>
        )}
        {list.next === null && list.entries.length > 0 && (
          <View ref={end} tabIndex={-1}>
            <Text>{t("costs.entries_end")}</Text>
          </View>
        )}
      </View>
    </Panel>
  );
}
