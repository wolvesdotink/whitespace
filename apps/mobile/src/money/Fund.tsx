import { graphemes, Notice, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { newCreationKey } from "../members/CreateScreen";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { checkBio } from "../profile/rules";
import type { AccountApi, Outcome } from "../session/controller";
import { type Problem, pageRefusal } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { centsOf, euros } from "./amount";
import type { FundRecord, SplitApi } from "./api";

type Entry = FundRecord["entries"][number];

/** How many entries stand there before the reader asks for the others. */
const FIRST = 5;
/** The most grapheme clusters of what an entry was for. */
const WORDS_MAX = 200;

/** The day `YYYY-MM-DD` in the reader's words. */
const dayOf = (intl: IntlShape, day: string) =>
  intl.formatDate(`${day}T00:00:00Z`, { dateStyle: "medium", timeZone: "UTC" });

function lineOf(intl: IntlShape, { spent_on, amount, words }: Entry): string {
  const values = { day: dayOf(intl, spent_on), amount: euros(intl, amount) };
  return words == null
    ? intl.formatMessage({ id: "money.fund.takenBack" }, values)
    : intl.formatMessage({ id: "money.fund.entry" }, { ...values, words: isolate(words) });
}

/**
 * What the owner of a project says its fund is for and was spent on, the
 * newest day first. `takeBack` stands with each entry for the owner.
 */
export function FundPart({
  record: { purpose, entries },
  takeBack,
}: {
  record: FundRecord;
  takeBack?: (entry: Entry, line: string) => React.ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [all, setAll] = useState(false);
  const list = useRef<FocusTarget>(null);
  const shown = all ? entries : entries.slice(0, FIRST);
  return (
    <View testID="fund" style={{ gap: theme.space.sm }}>
      <Text variant="label">{intl.formatMessage({ id: "money.fund.for" })}</Text>
      <Text>{purpose || intl.formatMessage({ id: "money.fund.unsaid" })}</Text>
      <View ref={list} tabIndex={-1}>
        <Text variant="label">{intl.formatMessage({ id: "money.fund.spent" })}</Text>
      </View>
      {entries.length === 0 && <Text>{intl.formatMessage({ id: "money.fund.nothing" })}</Text>}
      {shown.map((entry) => {
        const line = lineOf(intl, entry);
        return (
          <View key={entry.id} style={{ gap: theme.space.sm }}>
            <Text>{line}</Text>
            {entry.words != null && takeBack?.(entry, line)}
          </View>
        );
      })}
      {shown.length < entries.length && (
        <PillButton
          label={intl.formatMessage({ id: "money.fund.all" })}
          onPress={() => {
            setAll(true);
            // The button is gone, and what it brought stands under this.
            focus(list.current);
          }}
        />
      )}
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "money.fund.unchecked" })}
      </Text>
    </View>
  );
}

/**
 * The day that a person writes as 2026-05-31 or 31.05.2026, as `YYYY-MM-DD`,
 * or `null`. Slashes are refused, never guessed at: 05/06 is May to one
 * reader and June to another.
 */
export function dayIn(text: string): string | null {
  const [, y, m, d] = /^\s*(\d{4})-(\d{1,2})-(\d{1,2})\s*$/.exec(text) ?? [];
  const [, day = d, month = m, year = y] =
    /^\s*(\d{1,2})\.\s*(\d{1,2})\.\s*(\d{4})\s*$/.exec(text) ?? [];
  if (day === undefined || month === undefined || year === undefined) return null;
  const written = `${year}-${month.padStart(2, "0")}-${day.padStart(2, "0")}`;
  const time = Date.parse(`${written}T00:00:00Z`);
  // A day that the month does not have reads as one of the next month, or as none.
  const isDay =
    Number(year) > 0 && !Number.isNaN(time) && new Date(time).toISOString().startsWith(written);
  return isDay ? written : null;
}

/** How far ahead of UTC the hub lets a day be: where the day begins first. */
const FIRST_ZONE = 14 * 60 * 60 * 1000;

/** Whether `day` has begun nowhere on earth at `now`. The hub takes no such day. */
export const isAhead = (day: string, now: number) =>
  day > new Date(now + FIRST_ZONE).toISOString().slice(0, 10);

/** What a request was about: the purpose, a new entry, or the id of the one to take back. */
type Of = "purpose" | "entry" | (string & {});

/** Where the owner of `project` says what the fund is for, and adds and takes back what it was spent on. */
export function FundForms({
  api,
  money,
  project,
  record,
  again,
}: {
  api: AccountApi;
  /** The requests in the name of who owns the project. */
  money: SplitApi;
  project: string;
  record: FundRecord;
  /**
   * Reads what the hub has now, also after a request that failed, or answers
   * `null`. It gets the answer to the request, for when it cannot read.
   */
  again: (sent: Outcome<FundRecord>) => Promise<FundRecord | null>;
}) {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const [asking, setAsking] = useState(false);
  const [failed, setFailed] = useState<{ of: Of; problem: Problem } | null>(null);
  // What the person typed, and what stood when they began. `null` while the
  // field shows what stands.
  const [typed, setTyped] = useState<{ text: string; began: string } | null>(null);
  const [draft, setDraft] = useState(emptyDraft);
  const saved = useRef<FocusTarget>(null);
  const list = useRef<FocusTarget>(null);
  /** Sends `request`. What stands afterwards decides, since an answer can be lost. */
  const send = async (
    of: Of,
    request: Promise<Outcome<FundRecord>>,
    stands: (now: FundRecord) => boolean,
  ) => {
    setAsking(true);
    setFailed(null);
    const sent = await request;
    const now = await again(sent);
    setAsking(false);
    const done = sent.ok || (now !== null && stands(now));
    if (!done) setFailed({ of, problem: sent.problem });
    return done;
  };
  // The hub's words for these are about a page's name and description.
  const refusal = failed && pageRefusal(failed.problem);
  const told = failed?.of === "purpose" && refusal === "words_changed";
  const notice = (of: Of) => {
    if (failed?.of !== of) return null;
    const id = told
      ? "money.fund.changed"
      : refusal === "description_too_long" ||
          refusal === "description_bad_characters" ||
          refusal === "too_many_line_breaks"
        ? of === "purpose"
          ? "money.fund.purposeWrong"
          : "money.fund.whatWrong"
        : undefined;
    return id === undefined ? (
      <ProblemNotice problem={failed.problem} testID="fund-problem" />
    ) : (
      <Notice text={intl.formatMessage({ id })} testID="fund-problem" />
    );
  };
  const day = dayIn(draft.day);
  const amount = centsOf(draft.amount);
  const words = draft.words.trim();
  const refused = graphemes(words).length > WORDS_MAX || /[\r\n]/.test(words);
  const ahead = day !== null && isAhead(day, Date.now());
  const dayWrong = ahead || (day === null && draft.day.trim().length >= 8);
  const purpose = typed?.text ?? record.purpose;
  const wrong = checkBio(purpose) !== null;
  const same = purpose.trim() === record.purpose;
  useUnloadGuard(!same || [draft.day, draft.amount, draft.words].some((text) => text !== ""));
  // The purpose replaces what stood when the person began, or what stands
  // since they were told that somebody changed it.
  const began = told || typed === null ? record.purpose : typed.began;
  const savePurpose = async () => {
    setTyped({ text: purpose, began });
    const stands = (now: FundRecord) => now.purpose === purpose.trim();
    if (!(await send("purpose", money.sayPurpose(project, purpose, began), stands))) return;
    setTyped(null);
    announcer.say("money.fund.saved");
    // The button to save is off now, and a browser would drop the focus.
    focus(saved.current);
  };
  const change = (next: Partial<typeof draft>) =>
    // Another id, since the hub takes a repeat of one as the same entry.
    setDraft({ ...draft, ...next, id: newCreationKey() });
  const add = async () => {
    if (day === null || !amount) return;
    const entry = { spent_on: day, amount, words };
    const { id } = draft;
    const isThere = (now: FundRecord) => now.entries.some((entry) => entry.id === id);
    if (!(await send("entry", money.addSpent(project, id, entry), isThere))) return;
    setDraft(emptyDraft());
    announcer.say("money.fund.added");
    focus(list.current);
  };
  const takeBack = async (id: string) => {
    const isGone = (now: FundRecord) =>
      now.entries.some((entry) => entry.id === id && entry.words == null);
    if (!(await send(id, money.takeSpentBack(project, id), isGone))) return;
    announcer.say("money.fund.tookBack");
    focus(list.current);
  };
  return (
    <>
      <Panel gap="lg" testID="fund-purpose">
        <View ref={saved} tabIndex={-1}>
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.fund.for" })}
          </Text>
        </View>
        <TextField
          testID="purpose"
          label={intl.formatMessage({ id: "money.fund.purpose" })}
          value={purpose}
          onChangeText={(text) => setTyped({ text, began })}
          multiline
          hint={intl.formatMessage({ id: "money.goal.wordsHint" })}
          {...(wrong && { error: intl.formatMessage({ id: "money.fund.purposeWrong" }) })}
          disabled={asking}
        />
        {notice("purpose")}
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "money.fund.save" })}
          disabled={asking || wrong || same || purpose.trim() === ""}
          onPress={() => void savePurpose()}
        />
      </Panel>
      <Panel gap="lg" testID="fund-entries">
        <View ref={list} tabIndex={-1}>
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.fund.spent" })}
          </Text>
        </View>
        <Text>{intl.formatMessage({ id: "money.fund.addMeans" })}</Text>
        <TextField
          testID="spent-on"
          label={intl.formatMessage({ id: "money.fund.day" })}
          value={draft.day}
          onChangeText={(day) => change({ day })}
          autoComplete="off"
          hint={day === null ? intl.formatMessage({ id: "money.fund.dayHint" }) : dayOf(intl, day)}
          {...(dayWrong && {
            error: intl.formatMessage({
              id: ahead ? "money.fund.dayAhead" : "money.fund.dayWrong",
            }),
          })}
          disabled={asking}
        />
        <TextField
          testID="spent-amount"
          label={intl.formatMessage({ id: "money.fund.amount" })}
          value={draft.amount}
          onChangeText={(amount) => change({ amount })}
          inputMode="decimal"
          autoComplete="off"
          {...(!amount &&
            draft.amount.trim() !== "" && {
              error: intl.formatMessage({ id: "money.fund.amountWrong" }),
            })}
          disabled={asking}
        />
        <TextField
          testID="spent-words"
          label={intl.formatMessage({ id: "money.fund.what" })}
          value={draft.words}
          onChangeText={(words) => change({ words })}
          autoComplete="off"
          hint={intl.formatMessage({ id: "money.fund.whatHint" })}
          {...(refused && { error: intl.formatMessage({ id: "money.fund.whatWrong" }) })}
          disabled={asking}
        />
        {notice("entry")}
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "money.fund.add" })}
          disabled={asking || day === null || ahead || !amount || words === "" || refused}
          onPress={() => void add()}
        />
        <FundPart
          record={record}
          takeBack={(entry, line) => (
            <TakeBack
              {...{ line, asking }}
              refused={failed?.of === entry.id && notice(entry.id)}
              onTake={() => void takeBack(entry.id)}
            />
          )}
        />
      </Panel>
    </>
  );
}

/** Asks before an entry loses its words. */
function TakeBack({
  line,
  asking,
  refused,
  onTake,
}: {
  line: string;
  asking: boolean;
  /** Why the last try did not do it. */
  refused: React.ReactNode;
  onTake: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const label = intl.formatMessage({ id: NAMED_LABELS.takeSpentBack.label });
  if (!confirming) {
    const name = intl.formatMessage({ id: NAMED_LABELS.takeSpentBack.name }, { entry: line });
    return <PillButton ref={trigger} {...{ label, name }} disabled={asking} onPress={ask} />;
  }
  return (
    <Confirm
      question={intl.formatMessage({ id: "money.fund.takeBackConfirm" })}
      confirmLabel={label}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={onTake}
      onCancel={cancel}
      busy={asking}
      refused={refused}
      inScroll
    />
  );
}

const emptyDraft = () => ({ id: newCreationKey(), day: "", amount: "", words: "" });
