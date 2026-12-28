import type { CollaborationTerms, TermsPart, TermsSide } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { formatRate } from "../costs/format";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { euros, shares } from "../money/amount";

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
  const { answerDays: days, changeRounds: rounds, publicDays, payment, monthly } = terms;
  // The days say nothing about a story (collaborations protocol, section 5).
  const hasPost = terms.parts.some(({ kind }) => kind === "post");
  const title: Line = { field: "collaborations.terms.field.title", text: terms.title };
  const agreed: Line = {
    field: "collaborations.terms.field.agreed",
    text: terms.agreed || say("collaborations.terms.agreedNothing"),
  };
  const shared: Line[] = [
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
    agreed,
  ];
  if (monthly !== null && payment !== null)
    return [title, ...shared, ...monthLines(monthly, payment, intl, who)];
  return [
    title,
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
    ...shared,
    {
      field: "collaborations.terms.field.payment",
      text: payment === null ? say("collaborations.terms.paymentNone") : paid(payment, intl, who),
    },
  ];
}

/** What a month of a partnership costs, which is the last, and how one ends: section 5.7 of the protocol. */
export function monthLines(
  { fee, lastStart }: NonNullable<CollaborationTerms["monthly"]>,
  { payer, commissionRate }: NonNullable<CollaborationTerms["payment"]>,
  intl: IntlShape,
  who: Who,
): Line[] {
  const { kept, left } = shares(fee, commissionRate);
  const values = {
    amount: euros(intl, fee),
    kept: euros(intl, kept),
    left: euros(intl, left),
    rate: formatRate(intl, commissionRate),
    // The one of the two who does not read.
    who: who(payer) ?? who(payer === "first" ? "second" : "first") ?? "",
    by: who(payer) === null ? "you" : "other",
  };
  return [
    {
      field: "collaborations.terms.field.payment",
      text: intl.formatMessage({ id: "collaborations.terms.monthPaid" }, values),
    },
    {
      field: "collaborations.terms.field.lasts",
      text:
        lastStart === null
          ? intl.formatMessage({ id: "collaborations.terms.noLastMonth" })
          : intl.formatMessage(
              { id: "collaborations.terms.lastMonth" },
              { day: dateOf(intl, lastStart) },
            ),
    },
    {
      field: "collaborations.terms.field.monthEnds",
      text: intl.formatMessage({ id: "collaborations.terms.monthEnds" }, values),
    },
  ];
}

/** Who pays, what the platform keeps, and what a price means for the project. */
export function paid(
  { payer, commissionRate }: NonNullable<CollaborationTerms["payment"]>,
  intl: IntlShape,
  who: Who,
) {
  const rate = formatRate(intl, commissionRate);
  const name = who(payer);
  return name === null
    ? intl.formatMessage({ id: "collaborations.terms.paymentYou" }, { rate })
    : intl.formatMessage({ id: "collaborations.terms.payment" }, { rate, who: name });
}

/** Whether both have the words by which the hub knows a part from one version to the next. The price is none of them. */
export const sameWords = (a: TermsPart, b: TermsPart) =>
  a.kind === b.kind && a.by === b.by && a.lastDay === b.lastDay && a.shows === b.shows;

export const samePart = (a: TermsPart, b: TermsPart) => sameWords(a, b) && a.price === b.price;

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

/** What stands above the parts: a partnership owes them in each month. */
const PARTS = {
  once: "collaborations.terms.parts",
  monthly: "collaborations.terms.monthParts",
} as const satisfies Record<string, MessageId>;

/**
 * What became of the parts of `before`. `was` has each part that is new, with
 * `null`, or that has another price, with the part it was. `gone` are the others
 * that no longer stand there.
 */
function changesOf(parts: readonly TermsPart[], before: readonly TermsPart[]) {
  const gone = partsBeyond(before, parts);
  const was = new Map<TermsPart, TermsPart | null>();
  for (const part of partsBeyond(parts, before)) {
    const at = gone.findIndex((other) => sameWords(part, other));
    const [other = null] = at < 0 ? [] : gone.splice(at, 1);
    was.set(part, other);
  }
  return { was, gone };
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
  const { was, gone } = changesOf(terms.parts, before?.parts ?? terms.parts);
  return (
    <>
      <Panel testID="terms-lines">
        {linesOf(terms, intl, who).map(({ field, text }) => {
          const was = earlier?.find((line) => line.field === field)?.text;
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
      <Section
        title={intl.formatMessage({ id: PARTS[terms.monthly === null ? "once" : "monthly"] })}
      >
        {terms.parts.map((part, at) => (
          // Parts have no id, and two can say the same.
          // biome-ignore lint/suspicious/noArrayIndexKey: a version never changes.
          <PartPanel key={at} {...{ part, who }} payment={terms.payment} was={was.get(part)} />
        ))}
      </Section>
      {gone.length > 0 && (
        <Section title={intl.formatMessage({ id: "collaborations.terms.partsGone" })}>
          {gone.map((part, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: a version never changes.
            <PartPanel key={at} {...{ part, who }} payment={before?.payment ?? null} />
          ))}
        </Section>
      )}
    </>
  );
}

function PartPanel({
  part,
  payment,
  who,
  was,
}: {
  part: TermsPart;
  payment: CollaborationTerms["payment"];
  who: Who;
  /** The part with its earlier price, `null` for a new one. */
  was?: TermsPart | null | undefined;
}) {
  const intl = useIntl();
  const amount = (price: number | null) => (price === null ? "none" : euros(intl, price));
  return (
    <Panel testID="terms-part">
      {was !== undefined && (
        <Text variant="label">
          {was === null
            ? intl.formatMessage({ id: "collaborations.terms.partNew" })
            : intl.formatMessage(
                { id: "collaborations.terms.partPrice" },
                { was: amount(was.price), now: amount(part.price) },
              )}
        </Text>
      )}
      <PartWords {...{ part, payment, who }} />
    </Panel>
  );
}

/** What a price says to its reader: what the platform keeps of it, and what is left for `name`, `null` for the reader. */
export function priceWords(intl: IntlShape, price: number, rate: number, name: string | null) {
  const { kept, left } = shares(price, rate);
  const money = {
    amount: euros(intl, price),
    kept: euros(intl, kept),
    left: euros(intl, left),
  };
  return name === null
    ? intl.formatMessage({ id: "collaborations.terms.priceYou" }, money)
    : intl.formatMessage({ id: "collaborations.terms.price" }, { ...money, who: name });
}

/** What a part is, who delivers it, what it shows, until when it goes live, if it is one of no partnership, and its price. */
export function PartWords({
  part: { kind, by, lastDay, shows, price },
  payment,
  who,
}: {
  part: TermsPart;
  /** Who pays by the version that has the part. */
  payment: CollaborationTerms["payment"];
  who: Who;
}) {
  const intl = useIntl();
  const name = who(by);
  return (
    <>
      <Text variant="label" level={3}>
        {name === null
          ? intl.formatMessage({ id: "collaborations.terms.partYou" }, { kind })
          : intl.formatMessage({ id: "collaborations.terms.part" }, { kind, who: name })}
      </Text>
      <Text>{shows}</Text>
      {lastDay !== 0 && (
        <Text tone="muted">
          {intl.formatMessage(
            { id: "collaborations.terms.partUntil" },
            { day: dateOf(intl, lastDay) },
          )}
        </Text>
      )}
      {price !== null && <Text>{priceWords(intl, price, payment?.commissionRate ?? 0, name)}</Text>}
      {kind === "story" && (
        <Text tone="muted">
          {intl.formatMessage({
            id: lastDay === 0 ? "collaborations.terms.storyGone" : "collaborations.terms.storyKept",
          })}
        </Text>
      )}
    </>
  );
}
