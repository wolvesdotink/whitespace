import type { CollaborationTerms, TermsPart, TermsSide } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";

const DAY = 86_400_000;

/** The date of `day`, the same for both sides: a day of the terms is one in UTC, wherever the reader is. */
export const dateOf = (intl: IntlShape, day: number) =>
  intl.formatDate(day * DAY, { dateStyle: "long", timeZone: "UTC" });

/** Whom the terms name, as the reader sees it: `null` for the reader. */
export type Who = (side: TermsSide) => string | null;

type Line = { readonly field: MessageId; readonly text: string };

/**
 * What terms say beside their parts, one line for each thing agreed, always
 * the same ones in the same order. So two versions differ where a line does.
 */
function linesOf(terms: CollaborationTerms, intl: IntlShape, who: Who): Line[] {
  const say = (id: MessageId, values?: Record<string, number>) =>
    intl.formatMessage({ id }, values);
  const { answerDays: days, changeRounds: rounds, publicDays } = terms;
  // The days say nothing about a story (collaborations protocol, section 5).
  const hasPost = terms.parts.some(({ kind }) => kind === "post");
  return [
    { field: "collaborations.terms.field.title", text: terms.title },
    {
      field: "collaborations.terms.field.owner",
      text: who(terms.owner) ?? say("collaborations.terms.ownerYou"),
    },
    {
      field: "collaborations.terms.field.answerDays",
      text: say("collaborations.terms.answerDays", { days }),
    },
    {
      field: "collaborations.terms.field.changeRounds",
      text: say("collaborations.terms.changeRounds", { rounds }),
    },
    {
      field: "collaborations.terms.field.publicDays",
      text: hasPost
        ? say("collaborations.terms.publicDays", { days: publicDays })
        : say("collaborations.terms.publicDaysNone"),
    },
    {
      field: "collaborations.terms.field.figures",
      text: say(
        terms.sharesFigures ? "collaborations.terms.figuresYes" : "collaborations.terms.figuresNo",
      ),
    },
    {
      field: "collaborations.terms.field.agreed",
      text: terms.agreed || say("collaborations.terms.agreedNothing"),
    },
  ];
}

export const samePart = (a: TermsPart, b: TermsPart) =>
  a.kind === b.kind && a.by === b.by && a.lastDay === b.lastDay && a.shows === b.shows;

/** The parts of `of` that `among` does not have. The same part twice needs two there. */
export function partsBeyond(of: readonly TermsPart[], among: readonly TermsPart[]): TermsPart[] {
  const left = [...among];
  return of.filter((part) => {
    const found = left.findIndex((other) => samePart(part, other));
    if (found >= 0) left.splice(found, 1);
    return found < 0;
  });
}

/** Whether two versions say the same to their reader. The order of the parts says nothing. */
export function saysTheSame(a: CollaborationTerms, b: CollaborationTerms, intl: IntlShape) {
  const lines = (terms: CollaborationTerms) => JSON.stringify(linesOf(terms, intl, (side) => side));
  return (
    lines(a) === lines(b) &&
    partsBeyond(a.parts, b.parts).length === 0 &&
    partsBeyond(b.parts, a.parts).length === 0
  );
}

/** The words of one version, with what stood in `before` where it says something else. */
export function TermsText({
  terms,
  before,
  who,
}: {
  terms: CollaborationTerms;
  before: CollaborationTerms | null;
  who: Who;
}) {
  const intl = useIntl();
  const earlier = before && linesOf(before, intl, who);
  const added = new Set(before === null ? [] : partsBeyond(terms.parts, before.parts));
  const gone = before === null ? [] : partsBeyond(before.parts, terms.parts);
  return (
    <>
      <Panel testID="terms-lines">
        {linesOf(terms, intl, who).map(({ field, text }, at) => {
          const was = earlier?.[at]?.text;
          return (
            <View key={field}>
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: field })}
              </Text>
              <Text>{text}</Text>
              {was !== undefined && was !== text && (
                <Text variant="label" testID="terms-before">
                  {intl.formatMessage(
                    { id: "collaborations.terms.before" },
                    { text: isolate(was) },
                  )}
                </Text>
              )}
            </View>
          );
        })}
      </Panel>
      <Section title={intl.formatMessage({ id: "collaborations.terms.parts" })}>
        {terms.parts.map((part, at) => (
          // Parts have no id, and two can say the same.
          // biome-ignore lint/suspicious/noArrayIndexKey: a version never changes.
          <PartPanel key={at} {...{ part, who }} isNew={added.has(part)} />
        ))}
      </Section>
      {gone.length > 0 && (
        <Section title={intl.formatMessage({ id: "collaborations.terms.partsGone" })}>
          {gone.map((part, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: a version never changes.
            <PartPanel key={at} {...{ part, who }} />
          ))}
        </Section>
      )}
    </>
  );
}

function PartPanel({
  part: { kind, by, lastDay, shows },
  who,
  isNew = false,
}: {
  part: TermsPart;
  who: Who;
  isNew?: boolean;
}) {
  const intl = useIntl();
  const name = who(by);
  const day = dateOf(intl, lastDay);
  return (
    <Panel testID="terms-part">
      {isNew && (
        <Text variant="label">{intl.formatMessage({ id: "collaborations.terms.partNew" })}</Text>
      )}
      <Text variant="label" level={3}>
        {name === null
          ? intl.formatMessage({ id: "collaborations.terms.partYou" }, { kind })
          : intl.formatMessage({ id: "collaborations.terms.part" }, { kind, who: name })}
      </Text>
      <Text>{shows}</Text>
      <Text tone="muted">
        {intl.formatMessage({ id: "collaborations.terms.partUntil" }, { day })}
      </Text>
    </Panel>
  );
}
