import { PillButton, Text, useTheme } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import type { useLinkTo } from "../navigation/useLinkTo";
import { dateOf } from "../statements/sentences";
import type { PartObjection } from "./api";
import { type MonthShown, mayAnswer, mayObject, type PartShown } from "./parts";

/** What one side wrote about the part and when, or that the hub does not show its words any more. */
export function Said({
  of,
  who,
  says,
  text,
}: {
  of: "part" | "month";
  who: string;
  says: string;
  text: string | null;
}) {
  const intl = useIntl();
  return (
    <View>
      <Text variant="label">{says}</Text>
      <Text>
        {text ?? intl.formatMessage({ id: "collaborations.objection.hidden" }, { of, who })}
      </Text>
    </View>
  );
}

/** What an objection without a decision waits for. */
function stateOf(
  intl: IntlShape,
  { answer_by, stated_at, decide_by = null }: PartObjection,
  { by, who, payer, gone }: { by: "you" | "other"; who: string; payer: string; gone: boolean },
): string[] {
  if (decide_by === null)
    return [intl.formatMessage({ id: "collaborations.objection.undecided" }, { payer })];
  const isOver = answer_by * 1000 <= Date.now();
  const decides = intl.formatMessage(
    { id: "collaborations.objection.decides" },
    { by, who, payer, date: dateOf(decide_by) },
  );
  if (stated_at != null || gone) return [decides];
  const id = isOver ? "collaborations.objection.noAnswer" : "collaborations.objection.answerBy";
  return [intl.formatMessage({ id }, { by, who, date: dateOf(answer_by) }), decides];
}

/**
 * What the side that paid has against the part, or the month, what the other side says to
 * it, and what Whitespace decided about the money. Each side goes on from here
 * to write its one text, as long as it can.
 */
export function ObjectionOfPart({
  shown,
  own,
  other,
  gone,
  number,
  write,
}: {
  shown: PartShown | MonthShown;
  /** The organisation for which the reader acts, or `null` for themselves. */
  own: string | null;
  /** What names the other side. */
  other: string;
  /** Whether the account of the other side is deleted, so that it answers nothing. */
  gone: boolean;
  /** The number of the part, `null` for the only one. */
  number: number | null;
  /** Opens the form. */
  write: ReturnType<ReturnType<typeof useLinkTo>>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { isOwn, money, objection, objectUntil } = shown;
  const of = "month" in shown ? "month" : "part";
  if (money === null) return null;
  const by = isOwn ? "you" : "other";
  const payer = isOwn ? other : isolate(own ?? "");
  const button = (id: "collaborations.objection.object" | "collaborations.objection.answer") => {
    const label = intl.formatMessage({ id }, { of });
    const name =
      number !== null &&
      intl.formatMessage({ id: "collaborations.money.ofPart" }, { number, label });
    return <PillButton {...{ label, ...write, ...(name !== false && { name }) }} />;
  };
  if (objection === null) {
    if (mayObject(shown))
      return (
        <View testID="part-objection" style={{ gap: theme.space.md }}>
          <Text>
            {objectUntil === null
              ? intl.formatMessage({ id: "collaborations.objection.toDraft" })
              : intl.formatMessage(
                  { id: "collaborations.objection.until" },
                  { of, date: dateOf(objectUntil) },
                )}
          </Text>
          {button("collaborations.objection.object")}
        </View>
      );
    // A part can be live without a last day to object. Why that is concerns only its author,
    // so the page says nothing of it (decision 0011, "Withheld from the start").
    const isOver = money === "released" || (money !== "returned" && objectUntil !== null);
    if (of === "month" || isOwn || !isOver) return null;
    return (
      <Text testID="part-objection">
        {intl.formatMessage({ id: "collaborations.objection.over" })}
      </Text>
    );
  }
  const { decision = null, stated_at = null } = objection;
  const said = (id: "collaborations.objection.objected" | "collaborations.objection.answered") =>
    intl.formatMessage(
      { id },
      {
        of,
        by: isOwn === (id === "collaborations.objection.answered") ? "you" : "other",
        who: other,
        date: dateOf(
          id === "collaborations.objection.answered" ? (stated_at ?? 0) : objection.objected_at,
        ),
      },
    );
  return (
    <View testID="part-objection" style={{ gap: theme.space.md }}>
      <Said
        of={of}
        who={other}
        says={said("collaborations.objection.objected")}
        text={objection.text ?? null}
      />
      {stated_at !== null && (
        <Said
          of={of}
          who={other}
          says={said("collaborations.objection.answered")}
          text={objection.statement ?? null}
        />
      )}
      {decision === null ? (
        stateOf(intl, objection, { by, who: other, payer, gone }).map((words) => (
          <Text key={words}>{words}</Text>
        ))
      ) : (
        <Said
          of={of}
          who={other}
          says={intl.formatMessage(
            { id: "collaborations.objection.decided" },
            { outcome: decision.outcome, by, who: other, payer, date: dateOf(decision.decided_at) },
          )}
          text={decision.reason}
        />
      )}
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "collaborations.objection.court" })}
      </Text>
      {mayAnswer(shown) && button("collaborations.objection.answer")}
    </View>
  );
}
