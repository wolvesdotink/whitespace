// The form that decides an open case. What the moderator chooses and types
// lives in this component's state only, and goes with it: leaving the case
// drops it, and nothing of it reaches storage, the address or a cache.

import { type StaffClient, systemClock } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Checkbox, Panel, Text, TextField, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useText } from "../i18n";
import {
  AREA_RULES,
  type AuthorRecord,
  areaOf,
  bodyOf,
  type Closing,
  caseOutcomesFor,
  type Draft,
  draftFor,
  FIELD_ERRORS,
  type Field,
  findsFault,
  GROUNDS,
  type Ground,
  lesserOutcomesOf,
  matchedDraft,
  notFollowedFor,
  offeredFields,
  offeredSanctions,
  offersDelisting,
  outcomeHintOf,
  questionOf,
  type ReportView,
  RULES,
  SET_ASIDE_DAYS,
  SUSPENSION_DAYS,
  sentOf,
  staysInternal,
  suspensionBasisOf,
  suspensionEnd,
  topicOf,
  unseenImagesOf,
  unseenOf,
} from "./decision";
import { Choice, SendControls, useSending } from "./form";
import {
  areaName,
  type Decision,
  FIELD_LABELS,
  type Kind,
  lacksMessages,
  type MessagesShown,
  type OrderView,
  plain,
  type Shown,
  saysOther,
} from "./words";

export function DecisionForm({
  client,
  caseId,
  content,
  startedBy,
  known,
  reports,
  orders,
  me,
  record,
  ownerRemovals,
  onDecided,
  onClosedFirst,
}: {
  client: StaffClient;
  caseId: string;
  /** What the case names and what the page shows of it. */
  content: Shown;
  /** What started the case: `report`, `appeal`, `order` or `scan`. */
  startedBy: string;
  /** The content ids of the pictures that a list of known pictures knows, as the page names them. */
  known: readonly string[];
  reports: readonly ReportView[];
  /** The orders of authorities that name the content and hold. */
  orders: readonly OrderView[];
  /** The staff id of who decides. */
  me: string;
  /** What counts against the author, or `null` without an account to suspend or close. */
  record: AuthorRecord | null;
  /** What organisations of the author or the owners had removed, on which no measure rests. */
  ownerRemovals: number;
  /** The hub took the decision; `unfounded` says that it called reports so. */
  onDecided: (decision: Decision, unfounded: boolean) => void;
  /** Another moderator decided first (`case_closed`). */
  onClosedFirst: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const { kind } = content;
  const intl = useIntl();
  const [draft, setDraft] = useState<Draft>(() => draftFor(orders, known));
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const sending = useSending(
    (body: Parameters<StaffClient["decide"]>[1], signal) => client.decide(caseId, body, signal),
    sentOf,
    {
      done: (decision) =>
        onDecided(
          decision,
          draft.outcome === "no_action" && Object.keys(draft.unfounded).length > 0,
        ),
      first: onClosedFirst,
      field: (field) => setErrors([field]),
    },
  );

  const change = (next: Partial<Draft>, field: Field) => {
    setDraft({ ...draft, ...next });
    setErrors(errors.filter((error) => error !== field));
    sending.clear();
  };
  const ask = (draft: Draft) => {
    const checked = bodyOf(draft, content, systemClock());
    if (!checked.ok) return setErrors(checked.fields);
    setErrors([]);
    sending.ask(checked.body);
  };

  const ordered = draft.ordered !== null;
  const area = areaOf(content);
  const parts = [topicOf(content) !== null && "topic", area !== null && "area"].filter(Boolean);
  const lesser = ordered ? [] : lesserOutcomesOf(content);
  const outcomes = caseOutcomesFor(startedBy, kind, lesser).filter(
    (value) => value !== "warned" || !lacksMessages(content),
  );
  const reasons = notFollowedFor(orders, me);
  const locked = sending.stage.kind !== "editing";
  const errorOf = (field: Field) =>
    errors.includes(field) ? t(FIELD_ERRORS[field], { kind }) : undefined;
  const unseen = unseenOf(t, content);
  const { outcome } = draft;
  const acts = findsFault(outcome);
  const { suspend, closings } = offeredSanctions(
    acts && !draft.silent ? draft.ground : null,
    record,
    draft.fields,
  );
  const wayOut = (refusal: AdminMessageId) => {
    const label = WITHOUT_SANCTION.get(refusal);
    if (label === undefined) return null;
    const without = { ...draft, sanction: null, closing: null };
    const onPress = () => {
      setDraft(without);
      ask(without);
    };
    return { label: t(label), onPress };
  };
  return (
    <>
      <Text variant="title" level={2}>
        {t("decide.title")}
      </Text>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <Choice
            label={t("decide.outcome")}
            options={outcomes.map((value) => ({
              value,
              label: t(`decide.outcome_${value}`, { kind }),
              hint:
                known.length > 0 && value === "no_action"
                  ? t("decide.outcome_no_action_known_hint", { kind })
                  : outcomeHintOf(t, value, content, suspend || closings.length > 0, outcome),
            }))}
            chosen={outcome}
            onChoose={(value) => change({ outcome: value }, "outcome")}
            error={errorOf("outcome")}
            disabled={locked}
          />
          {parts.length > 0 && ordered && (
            <Text>{t("decide.part_ordered", { parts: parts.join("_") })}</Text>
          )}
          {outcome === "area_removed" && (
            <Choice
              label={t("decide.area_rule")}
              options={AREA_RULES.map((value) => ({
                value,
                label: t(`decide.area_rule_${value}`),
              }))}
              chosen={AREA_RULES.find((value) => value === draft.rule) ?? null}
              onChoose={(rule) => change({ rule }, "rule")}
              error={errors.includes("rule") ? t("decide.error.area_rule") : undefined}
              disabled={locked}
            />
          )}
          {outcome === "no_action" && draft.ordered !== null && (
            <>
              <Choice
                label={t("decide.not_followed")}
                options={reasons.map((value) => ({
                  value,
                  label: t(`not_followed.${value}`),
                  hint: t(`decide.not_followed_${value}_hint`),
                }))}
                chosen={draft.notFollowed}
                onChoose={(notFollowed) => change({ notFollowed }, "not_followed")}
                error={errorOf("not_followed")}
                disabled={locked}
              />
              {!reasons.includes("not_an_order") && <Text>{t("decide.not_followed_second")}</Text>}
            </>
          )}
          {outcome === "removed" && known.length > 0 && (
            <Choice
              label={t("decide.matched")}
              options={(["yes", "no"] as const).map((value) => ({
                value,
                label: t(`decide.matched_${value}`),
                hint: t(`decide.matched_${value}_hint`, { kind }),
              }))}
              chosen={draft.matched === null ? null : draft.matched ? "yes" : "no"}
              onChoose={(value) =>
                change(matchedDraft(value === "yes", record, offeredFields(content)), "matched")
              }
              error={errorOf("matched")}
              disabled={locked}
            />
          )}
          {acts && (
            <RemovalFields
              content={content}
              draft={draft}
              change={(next, field) =>
                // What another ground or field offers is chosen anew.
                change(
                  field === "ground" || field === "fields"
                    ? { ...next, sanction: null, closing: null }
                    : next,
                  field,
                )
              }
              errorOf={errorOf}
              locked={locked}
            />
          )}
          {acts && draft.ground !== null && record !== null && (
            <EarlierDecisions record={record} ground={draft.ground} fields={draft.fields} />
          )}
          {acts && draft.ground !== null && ownerRemovals > 0 && (
            <Text>{t("decide.owner_removals", { count: ownerRemovals })}</Text>
          )}
          {suspend && draft.sanction !== "close" && (
            <Suspension
              kind={kind}
              draft={draft}
              change={(next) => change(next, "suspend_until")}
              error={errorOf("suspend_until")}
              locked={locked}
            />
          )}
          {closings.length > 0 && draft.sanction !== "suspend" && (
            <AccountClosing
              kind={kind}
              closings={closings}
              draft={draft}
              change={(next) => change(next, "close_account")}
              error={errorOf("close_account")}
              locked={locked}
            />
          )}
          {outcome === "no_action" && (
            <UnfoundedReports
              reports={reports}
              draft={draft}
              change={(unfounded) => change({ unfounded }, "unfounded")}
              error={errorOf("unfounded")}
              locked={locked}
            />
          )}
          {outcome !== null && (
            <Explanation
              content={content}
              draft={draft}
              change={(next) => change(next, "explanation")}
              error={errorOf("explanation")}
              locked={locked}
            />
          )}
          {unseen !== null && <Text testID="unseen">{unseen}</Text>}
          <SendControls
            sending={sending}
            question={(body) =>
              questionOf(
                t,
                body,
                kind,
                draft.days,
                area === null ? "" : areaName(area, intl.locale),
              )
            }
            words={{
              submit: "decide.submit",
              confirm:
                acts && draft.sanction === "close" ? "decide.confirm_close" : "decide.confirm",
              sending: "decide.sending",
              lost: "decide.lost",
            }}
            values={{ kind }}
            wayOut={wayOut}
            onSubmit={() => ask(draft)}
          />
        </View>
      </Panel>
    </>
  );
}

/**
 * The words of the decision `draft` holds, under who reads them: the author,
 * or the team alone while they stay internal. The case's form and a
 * complaint's reversal with a removal ask for them alike.
 */
export function Explanation({
  content,
  draft,
  change,
  error,
  locked,
}: {
  content: Shown;
  draft: Draft;
  change: (next: Partial<Draft>) => void;
  error: string | undefined;
  locked: boolean;
}) {
  const t = useText();
  const internal = staysInternal(draft, content);
  const values = { kind: content.kind, outcome: draft.outcome ?? "other" };
  return (
    <TextField
      label={t(internal ? "decide.reason" : "decide.explanation", values)}
      hint={t(internal ? "decide.reason_hint" : "decide.explanation_readers", values)}
      {...(error !== undefined && { error })}
      value={internal ? draft.reason : draft.explanation}
      onChangeText={(text) => change(internal ? { reason: text } : { explanation: text })}
      multiline
      disabled={locked}
    />
  );
}

/**
 * Which reports are manifestly unfounded, one choice for each that the hub
 * lets the decision call so, with what counts against its reporter and only
 * the measures it allows. No choice is made at the start.
 */
function UnfoundedReports({
  reports,
  draft: { unfounded },
  change,
  error,
  locked,
}: {
  reports: readonly ReportView[];
  draft: Draft;
  change: (unfounded: Draft["unfounded"]) => void;
  error: string | undefined;
  locked: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  const offered = reports.flatMap(({ report_id: id, reporter_record: record, ...report }) =>
    record == null ? [] : [{ id, record, ...report }],
  );
  if (offered.length === 0) return null;
  const without = (id: string) =>
    Object.fromEntries(Object.entries(unfounded).filter(([other]) => other !== id));
  return (
    <View style={{ gap: theme.space.md }}>
      <View style={{ gap: theme.space.xs }}>
        <Text variant="label">{t("decide.unfounded")}</Text>
        <Text variant="caption">{t("decide.unfounded_hint")}</Text>
      </View>
      {offered.map(({ id, record, received_at, category }, at) => {
        const which = t("decide.unfounded_report", {
          received: received_at * 1000,
          category: t(`category.${category}`),
        });
        return (
          <View key={id} style={{ gap: theme.space.xs }}>
            <Choice
              label={which}
              options={(["none", ...record.measures] as const).map((value) => ({
                value,
                label: t(`decide.unfounded_${value}`, { days: SET_ASIDE_DAYS }),
              }))}
              chosen={unfounded[id] ?? "none"}
              onChoose={(value) =>
                change(value === "none" ? without(id) : { ...unfounded, [id]: value })
              }
              error={at === offered.length - 1 ? error : undefined}
              disabled={locked}
              name={(text) =>
                text === which ? text : t("complaint.name", { action: text, who: which })
              }
            />
            <Text variant="caption">
              {t("decide.unfounded_record", {
                reports: record.reports,
                unfounded: record.unfounded,
              })}
            </Text>
          </View>
        );
      })}
    </View>
  );
}

/** The way on from each refusal of what a removal does to the account: the same removal alone. */
const WITHOUT_SANCTION: ReadonlyMap<AdminMessageId, AdminMessageId> = new Map([
  ["decide.no_prior_warning", "decide.without_suspension"],
  ["decide.no_repeated_breaches", "decide.without_suspension"],
  ["decide.no_prior_suspension", "decide.without_closing"],
]);

/**
 * What counts against the author for a removal on `ground`: how many earlier
 * removals, the ground and the day of each, what a suspension would rest on
 * or why the form offers none, and whether the content came after one that
 * stands. It stands beside the measures, after the ground is chosen, so that
 * it does not colour the judgement of the content.
 */
function EarlierDecisions({
  record,
  ground,
  fields,
}: {
  record: AuthorRecord;
  ground: Ground;
  fields: Draft["fields"];
}) {
  const t = useText();
  const theme = useTheme();
  const closes = offeredSanctions(ground, record, fields).closings.includes("after_suspension");
  return (
    <View testID="author-record" style={{ gap: theme.space.xs }}>
      <Text>{t("decide.record", { count: record.removals.length })}</Text>
      {record.removals.length > 0 && (
        <Text variant="caption">
          {record.removals
            .map(({ ground, decided_at }) =>
              t("decide.record_removal", { ground, decided: decided_at * 1000 }),
            )
            .join("\n")}
        </Text>
      )}
      <Text>{t(suspensionBasisOf(ground, record, fields), { count: record.removals.length })}</Text>
      <Text>{t(closes ? "decide.record_suspended" : "decide.record_unsuspended")}</Text>
    </View>
  );
}

/**
 * Whether the author is suspended with the removal, off at the start, and
 * for how many days: a few to press and a field that holds the number
 * either way, empty at the start so no length is taken by accident. The end
 * under it is counted from now, and the question counts it again.
 */
function Suspension({
  kind,
  draft,
  change,
  error,
  locked,
}: {
  kind: Kind;
  draft: Draft;
  change: (next: Partial<Draft>) => void;
  error: string | undefined;
  locked: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  const { days } = draft;
  const until = suspensionEnd(days, systemClock());
  return (
    <View style={{ gap: theme.space.md }}>
      <Checkbox
        label={t("decide.suspend", { kind })}
        hint={t("decide.suspend_facts")}
        checked={draft.sanction === "suspend"}
        onChange={(on) => change({ sanction: on ? "suspend" : null })}
        disabled={locked}
      />
      {draft.sanction === "suspend" && (
        <>
          <Choice
            label={t("decide.suspend_for")}
            options={SUSPENSION_DAYS.map((value) => ({
              value,
              label: t("decide.suspend_days", { days: Number(value) }),
            }))}
            chosen={SUSPENSION_DAYS.find((value) => value === days.trim()) ?? null}
            onChoose={(value) => change({ days: value })}
            error={undefined}
            disabled={locked}
          />
          <TextField
            label={t("decide.suspend_number")}
            hint={
              until === null
                ? t("decide.suspend_number_hint")
                : t("decide.suspend_end", { until: until * 1000 })
            }
            {...(error !== undefined && { error })}
            value={days}
            onChangeText={(text) => change({ days: text })}
            inputMode="numeric"
            autoComplete="off"
            disabled={locked}
          />
        </>
      )}
    </View>
  );
}

/**
 * Whether the author's account is closed with the removal, off at the
 * start, and what that rests on, which nothing chooses for the moderator,
 * also not after the closing was turned off and on again.
 */
function AccountClosing({
  kind,
  closings,
  draft,
  change,
  error,
  locked,
}: {
  kind: Kind;
  closings: readonly Closing[];
  draft: Draft;
  change: (next: Partial<Draft>) => void;
  error: string | undefined;
  locked: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  const closes = draft.sanction === "close";
  return (
    <View style={{ gap: theme.space.md }}>
      <Checkbox
        label={t("decide.close", { kind })}
        hint={t("decide.close_facts")}
        checked={closes}
        onChange={(on) => change({ sanction: on ? "close" : null, closing: null })}
        disabled={locked}
      />
      {closes && (
        <Choice
          label={t("decide.closing")}
          options={closings.map((value) => ({
            value,
            label: t(`decide.closing_${value}`),
            hint: t(`decide.closing_${value}_hint`),
          }))}
          chosen={draft.closing}
          onChoose={(closing) => change({ closing })}
          error={error}
          disabled={locked}
        />
      )}
    </View>
  );
}

/**
 * The parts of the reported profile, each with its reported words, of which
 * the moderator chooses what is at fault. A part the profile says otherwise
 * by now can still be chosen, and says that this hides nothing. For the page of
 * an organisation or a project, whether its picture goes alone.
 */
function ProfileParts({
  content,
  chosen,
  onChoose,
  locked,
  ...group
}: {
  content: Shown;
  chosen: Draft["fields"];
  onChoose: (fields: Draft["fields"]) => void;
  error: string | undefined;
  locked: boolean;
  name: (text: string) => string;
}) {
  const t = useText();
  const theme = useTheme();
  const words =
    content.kind === "profile" && content.shown?.kind === "profile" ? content.shown : null;
  const heading = t(content.kind === "profile" ? "decide.fields" : "decide.page_fields");
  return (
    <Faults label={heading} {...group}>
      {offeredFields(content).map((field) => (
        <View key={field} style={{ gap: theme.space.xs }}>
          <Checkbox
            label={t(content.kind === "profile" ? FIELD_LABELS[field] : "decide.picture_alone")}
            checked={chosen.includes(field)}
            onChange={(on) => onChoose(on ? [...chosen, field] : chosen.filter((f) => f !== field))}
            disabled={locked}
          />
          {words !== null && field !== "picture" && (
            <Text variant="caption">{plain(words.reported[field] ?? "")}</Text>
          )}
          {words !== null && saysOther(words, field) && (
            <Text variant="caption" tone="muted">
              {t("decide.field_changed")}
            </Text>
          )}
        </View>
      ))}
    </Faults>
  );
}

/** The reported messages, by the numbers the page gives them, of which the moderator chooses those at fault. */
function MessagesAtFault({
  shown,
  chosen,
  onChoose,
  locked,
  ...group
}: {
  shown: MessagesShown | null;
  chosen: Draft["messages"];
  onChoose: (messages: Draft["messages"]) => void;
  error: string | undefined;
  locked: boolean;
  name: (text: string) => string;
}) {
  const t = useText();
  const messages = shown?.kind === "messages" ? shown.messages : [];
  return (
    <Faults label={t("decide.messages")} {...group}>
      <Text variant="caption">{t("decide.messages_hint")}</Text>
      {messages.map(({ message_id, received_at }, place) => (
        <Checkbox
          key={message_id}
          label={t("case.message", { number: place + 1, at: received_at * 1000 })}
          checked={chosen.includes(place)}
          onChange={(on) => onChoose(on ? [...chosen, place] : chosen.filter((p) => p !== place))}
          disabled={locked}
        />
      ))}
    </Faults>
  );
}

/** The choices of what is at fault under `label`, with the sentence on a missing one. */
function Faults({
  label,
  name,
  error,
  children,
}: {
  label: string;
  /** Gives the group the name screen readers hear. */
  name: (text: string) => string;
  error: string | undefined;
  children: ReactNode;
}) {
  const theme = useTheme();
  return (
    <View role="group" aria-label={name(label)} style={{ gap: theme.space.sm }}>
      <Text variant="label">{label}</Text>
      {children}
      {error !== undefined && (
        <Text variant="caption" role="alert">
          {error}
        </Text>
      )}
    </View>
  );
}

/**
 * What a removal of `content`, or a warning, takes beyond its explanation: for a profile
 * the parts at fault, or the messages at fault, the ground, then the law, whether it is terrorist
 * content and, where there is media to delist, whether it goes, or the rule. The case's form and a complaint's reversal with a removal ask for
 * it alike; each holds `draft` and its errors. `name` gives each choice
 * the name screen readers hear.
 */
export function RemovalFields({
  content,
  draft,
  change,
  errorOf,
  locked,
  name = (text) => text,
}: {
  content: Shown;
  draft: Draft;
  change: (next: Partial<Draft>, field: Field) => void;
  errorOf: (field: Field) => string | undefined;
  locked: boolean;
  name?: (text: string) => string;
}) {
  const t = useText();
  const theme = useTheme();
  const { kind } = content;
  const unseenImages = unseenImagesOf(content);
  const { ground } = draft;
  const lawError = errorOf("law");
  return (
    <>
      {offeredFields(content).length > 0 && (
        <ProfileParts
          content={content}
          chosen={draft.fields}
          onChoose={(fields) => change({ fields }, "fields")}
          error={errorOf("fields")}
          locked={locked}
          name={name}
        />
      )}
      {kind === "messages" && (
        <MessagesAtFault
          shown={content.shown}
          chosen={draft.messages}
          onChoose={(messages) => change({ messages }, "messages")}
          error={errorOf("messages")}
          locked={locked}
          name={name}
        />
      )}
      <Choice
        label={t("decide.ground")}
        options={GROUNDS.filter(
          (value) => value === "illegal" || (draft.ordered === null && draft.matched !== true),
        ).map((value) => ({ value, label: t(`decide.ground_${value}`) }))}
        chosen={ground}
        onChoose={(value) => change({ ground: value }, "ground")}
        error={errorOf("ground") ?? errorOf("delist_media")}
        disabled={locked}
        name={name}
      />
      {ground === "illegal" && (
        <>
          <TextField
            label={t("decide.law", { kind })}
            hint={t("decide.law_hint")}
            {...(lawError !== undefined && { error: lawError })}
            value={draft.law}
            onChangeText={(law) => change({ law }, "law")}
            disabled={locked}
          />
          {draft.ordered !== null && <Text>{t("decide.ordered_removal")}</Text>}
          {kind !== "messages" && (
            <Checkbox
              label={t("decide.terrorist")}
              hint={t("decide.terrorist_facts")}
              checked={draft.terrorist}
              onChange={(terrorist) => change({ terrorist }, "ground")}
              disabled={locked || draft.ordered === "terrorist"}
            />
          )}
          {offersDelisting(content, draft) && (
            <View style={{ gap: theme.space.xs }}>
              <Checkbox
                label={t("decide.delist", { kind })}
                hint={t("decide.delist_facts", { kind })}
                checked={draft.delist}
                onChange={(delist) => change({ delist }, "delist_media")}
                disabled={locked}
              />
              {unseenImages > 0 && (
                <Text variant="caption">
                  {t("decide.delist_unseen", { kind, count: unseenImages })}
                </Text>
              )}
            </View>
          )}
        </>
      )}
      {ground === "guideline" && (
        <Choice
          label={t("decide.rule", { kind })}
          options={RULES.map((value) => ({ value, label: t(`category.${value}`) }))}
          chosen={draft.rule}
          onChoose={(rule) => change({ rule }, "rule")}
          error={errorOf("rule")}
          disabled={locked}
          name={name}
        />
      )}
    </>
  );
}
