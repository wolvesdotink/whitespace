// What staff read to decide about an objection: who the sides are, until when
// somebody can decide, what both say, what they agreed and the drafts of the
// part. All but the terms is the hub's word, and the strings are other people's.

import { Panel, Text, useTheme } from "@whitespace/ui";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { useText } from "../i18n";
import { Quoted } from "../moderation/content";
import { when } from "../moderation/words";
import { money } from "../payments/words";
import {
  type Agreed,
  answerTo,
  liveOf,
  type ObjectionCase,
  type ObjectionMonth,
  shownOf,
  sidesOf,
  stateOf,
} from "./words";

export function ObjectionContent({
  id,
  view,
  agreed,
  livePost,
}: {
  id: string;
  view: ObjectionCase;
  agreed: Agreed | null;
  /** The post that stands below, if the part became one. */
  livePost: string | null;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { objection, drafts, month, last_day } = view;
  const { pays, delivers } = sidesOf(view);
  const { text, objected_at, statement, stated_at, answer_by, decision } = objection;
  return (
    <>
      <Panel testID="objection-now">
        <Text variant="title" level={2}>
          {t("objections.now")}
        </Text>
        <Text variant="caption" tone="muted" selectable>
          {t("objections.id_of", { id })}
        </Text>
        <Text>{stateOf(intl, view)}</Text>
        {decision != null && <Quoted label={t("objections.reason_was")} text={decision.reason} />}
        <Text>{t("objections.pays", { account: pays ?? "none" })}</Text>
        <Text>{t("objections.delivers", { account: delivers ?? "none" })}</Text>
      </Panel>
      <Panel testID="objection-said">
        <Text variant="title" level={2}>
          {t("objections.said")}
        </Text>
        {text == null ? (
          <Text>{t("objections.text_gone", { side: "pays" })}</Text>
        ) : (
          <Quoted label={t("objections.text", { date: when(intl, objected_at) })} text={text} />
        )}
        {statement != null && stated_at != null ? (
          <Quoted
            label={t("objections.statement", { date: when(intl, stated_at) })}
            text={statement}
          />
        ) : (
          <Text>
            {stated_at == null
              ? t("objections.no_statement", { date: when(intl, answer_by) })
              : t("objections.text_gone", { side: "delivers" })}
          </Text>
        )}
      </Panel>
      <Panel testID="objection-agreed">
        <Text variant="title" level={2}>
          {t("objections.agreed")}
        </Text>
        {agreed === null ? (
          <Text>{t(month == null ? "objections.no_terms" : "objections.no_month_terms")}</Text>
        ) : (
          <Terms agreed={agreed} note={view.terms?.note ?? ""} />
        )}
        {last_day != null && (
          <Text>{t("objections.last_day_moved", { day: dayOf(intl, last_day) })}</Text>
        )}
      </Panel>
      {month != null ? (
        <Month month={month} />
      ) : (
        <Panel testID="objection-drafts">
          <Text variant="title" level={2}>
            {t("objections.drafts")}
          </Text>
          <View role="list" style={{ gap: theme.space.lg }}>
            {drafts.map((one, index) => {
              const { id: draft, submitted_at, live_at, gone_at, note } = one.draft;
              return (
                <View key={draft} role="listitem" style={{ gap: theme.space.xs }}>
                  <Text variant="caption" tone="muted">
                    {t("objections.draft", {
                      number: drafts.length - index,
                      date: when(intl, submitted_at),
                    })}
                  </Text>
                  {one.words != null && one.words !== "" && (
                    <Quoted label={t("objections.draft_words")} text={one.words} />
                  )}
                  <Text>{t(shownOf(one, livePost))}</Text>
                  <Text>{answerTo(intl, one)}</Text>
                  {note != null && <Quoted label={t("objections.draft_note")} text={note} />}
                  {live_at != null && <Text>{t(liveOf(one), { date: when(intl, live_at) })}</Text>}
                  {gone_at != null && gone_at !== live_at && (
                    <Text>{t("objections.draft_taken", { date: when(intl, gone_at) })}</Text>
                  )}
                </View>
              );
            })}
          </View>
        </Panel>
      )}
    </>
  );
}

/** A day of the terms, which is one in UTC, given in days since the epoch. */
const dayOf = (intl: IntlShape, day: number) =>
  intl.formatDate(day * 86_400_000, { dateStyle: "medium", timeZone: "UTC" });

/** The month of a partnership that the objection is about, and what was published for it. */
function Month({ month: { begins_at, ends_at, posts } }: { month: ObjectionMonth }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Panel testID="objection-month">
      <Text variant="title" level={2}>
        {t("objections.month")}
      </Text>
      <Text>
        {ends_at == null
          ? t("objections.month_open", { from: when(intl, begins_at) })
          : t("objections.month_from", {
              from: when(intl, begins_at),
              until: when(intl, ends_at),
            })}
      </Text>
      <Text>{t("objections.month_posts", { some: String(posts.length > 0) })}</Text>
      {posts.length > 0 && (
        <View role="list" style={{ gap: theme.space.sm }}>
          {posts.map(({ post_id, story_id, published_at }) => {
            const id = post_id ?? story_id ?? "";
            return (
              <View key={id} role="listitem">
                <Text variant="caption" selectable>
                  {t("objections.month_post", {
                    ...{ id, kind: post_id == null ? "story" : "post" },
                    date: when(intl, published_at),
                  })}
                </Text>
              </View>
            );
          })}
        </View>
      )}
    </Panel>
  );
}

/** The part as both sides signed it, and the terms that count for it. Of a month, all that it owes. */
function Terms({ agreed: { terms, part }, note }: { agreed: Agreed; note: string }) {
  const t = useText();
  const intl = useIntl();
  const { number, title, agreed, answerDays, changeRounds, publicDays, monthly } = terms;
  return (
    <>
      <Quoted label={t("objections.terms_title", { number })} text={title} />
      {monthly !== null ? (
        <>
          <Text>{t("objections.month_fee", { price: money(intl, monthly.fee, "EUR") })}</Text>
          {terms.parts.map(({ kind, shows }, index) => (
            <View key={String(index)}>
              <Quoted label={t("objections.owes", { kind })} text={shows} />
              {kind === "post" && <Text>{t("objections.public_days", { days: publicDays })}</Text>}
            </View>
          ))}
        </>
      ) : part === null ? (
        <Text>{t("objections.no_part")}</Text>
      ) : (
        <>
          <Quoted label={t("objections.shows")} text={part.shows} />
          <Text>
            {t("objections.part", {
              kind: part.kind,
              price: part.price === null ? "none" : money(intl, part.price, "EUR"),
              day: dayOf(intl, part.lastDay),
            })}
          </Text>
          {part.kind === "post" && <Text>{t("objections.public_days", { days: publicDays })}</Text>}
        </>
      )}
      {monthly === null && (
        <Text>{t("objections.rounds", { days: answerDays, rounds: changeRounds })}</Text>
      )}
      {agreed !== "" && <Quoted label={t("objections.also_agreed")} text={agreed} />}
      {note !== "" && <Quoted label={t("objections.note")} text={note} />}
    </>
  );
}
