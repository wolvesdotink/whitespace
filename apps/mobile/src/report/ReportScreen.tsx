import type { MessageId } from "@whitespace/i18n";
import { Checkbox, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { COMPLAINT_MAX, complaintRoomOf } from "../compose/rules";
import { useFormGuard, useUnloadGuard } from "../compose/UnloadGuard";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { CopyButton } from "../organisations/CopyButton";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { mayHaveArrived, messageOf, type ReportField } from "../session/problems";
import {
  asksIdentity,
  CATEGORIES,
  categoriesFor,
  changed,
  EMPTY_DRAFT,
  formAfter,
  type Ground,
  grouped,
  type KeptReport,
  missingIn,
  type ReportDraft,
  type ReportForm,
  reportBody,
  SUBJECT_WORDS,
  type Subject,
  VOICE_WORDS,
} from "./report";

/** Where focus goes once the form's state changed. */
type Landing = "start" | "send" | "result" | ReportField;

const GROUNDS: readonly Ground[] = ["illegal", "guideline"];

/**
 * The form that reports `subject`, a page of its own. All ask the same and
 * send one body; only the sentences that name what is reported differ.
 * Opening it sends nothing; "Send report" sends one request through `api`.
 * What the person enters lives in memory until the hub took the report, in
 * `kept` also while the page is closed; nothing of it is stored, put in the
 * address or announced. While it shows the code of a report without an account that the
 * person did not copy, it asks before they leave.
 */
export function ReportScreen({
  api,
  subject,
  lostWords = "report.lost",
  begins,
  onLeave,
  actsFor,
  choose,
  after,
  kept,
}: {
  api: Pick<AccountApi, "reportPost">;
  subject: Subject;
  /** What to know once an answer got lost, until the hub took the report. */
  lostWords?: MessageId;
  /** What the reasons begin with, for the person to go on from or delete. */
  begins?: MessageId;
  /** Where "Back" and "Cancel" go, if not back to the page before. */
  onLeave?: () => void;
  /** Says for which organisation the person reports, if they do; the words then are about that. */
  actsFor?: ReactNode;
  /** What the person chooses of `subject`, above the reasons. They call `changed` with each choice, which takes the tick of good faith away. */
  choose?: (form: { readonly sending: boolean; readonly changed: () => void }) => ReactNode;
  /** What to do next, under the confirmation. */
  after?: ReactNode;
  /** Where what the person entered waits until they come back. */
  kept?: KeptReport;
}) {
  const intl = useIntl();
  const words = actsFor === undefined ? SUBJECT_WORDS[subject.kind] : VOICE_WORDS;
  const theme = useTheme();
  const back = useLeave();
  const leave = onLeave ?? back;
  const first = begins === undefined ? "" : `${intl.formatMessage({ id: begins })} `;
  const [begun] = useState(() => kept?.read() ?? { ...EMPTY_DRAFT, explanation: first });
  const [draft, setDraft] = useState<ReportDraft>(begun);
  useEffect(() => {
    if (draft !== begun) kept?.write(draft);
  }, [draft, begun, kept]);
  const reasons = draft.explanation === first ? "" : draft.explanation;
  const typed = [reasons, draft.name, draft.email].some((text) => text.trim() !== "");
  const [form, setForm] = useState<ReportForm>({ kind: "open", problem: null });
  // The code of a report without an account stands here and nowhere else.
  const [copied, setCopied] = useState(false);
  const loses = form.kind === "received" && form.receipt.code != null && !copied;
  useUnloadGuard(typed);
  useFormGuard((typed && kept === undefined) || loses, loses ? "openReport.leave" : undefined);
  const leaving = useConfirmation(loses);
  const [lost, setLost] = useState(false);
  const views = useRef<Partial<Record<Landing, FocusTarget | null>>>({});
  const keep = (target: Landing) => (view: FocusTarget | null) => {
    views.current[target] = view;
  };
  const landing = useRef<Landing | null>("start");
  useEffect(() => {
    if (form.kind === "sending") return;
    const target = landing.current;
    landing.current = null;
    if (target === null) return;
    const view = views.current[target] ?? null;
    // After a refusal of the whole request focus stays where the person
    // put it, unless it fell to the page with the button that turned off.
    if (target === "send") refocus(view);
    else focus(view);
  }, [form]);

  const body = reportBody(subject, draft);
  const send = async () => {
    if (form.kind !== "open" || body === null) return;
    setForm({ kind: "sending" });
    const next = formAfter(await api.reportPost(body));
    // The hub holds the report, or there is nothing left to report: what
    // the person entered has done its work.
    if (next.kind !== "open") {
      setDraft(EMPTY_DRAFT);
      // The person can have left the page.
      kept?.write(EMPTY_DRAFT);
    }
    const problem = next.kind === "open" ? next.problem : null;
    if (problem !== null && mayHaveArrived(problem)) setLost(true);
    landing.current =
      next.kind !== "open" ? "result" : problem?.kind === "report_field" ? problem.field : "send";
    setForm(next);
  };
  const change = (patch: Partial<ReportDraft>) => {
    setDraft((current) => changed(current, patch));
    // A refusal of a member ends with a change; a lost answer stays said.
    if (form.kind === "open" && form.problem?.kind === "report_field") {
      setForm({ kind: "open", problem: null });
    }
  };

  const done = leaving.confirming ? (
    <Confirm
      question={intl.formatMessage({ id: "openReport.leave" })}
      confirmLabel={intl.formatMessage({ id: "openReport.leaveAnyway" })}
      cancelLabel={intl.formatMessage({ id: "form.leave.stay" })}
      onConfirm={leave}
      onCancel={leaving.cancel}
    />
  ) : (
    <PillButton
      ref={leaving.trigger}
      label={intl.formatMessage({ id: "common.back" })}
      onPress={loses ? leaving.ask : leave}
    />
  );
  if (form.kind === "received" || form.kind === "gone") {
    return (
      <ActionScreen testID="report" actions={done}>
        <Panel gap="lg">
          <Text variant="headline" role="heading">
            {intl.formatMessage({ id: words.title })}
          </Text>
          {form.kind === "gone" ? (
            <View ref={keep("result")} tabIndex={-1} testID="report-result">
              <Text>{intl.formatMessage({ id: words.gone })}</Text>
            </View>
          ) : (
            <>
              <View ref={keep("result")} tabIndex={-1} testID="report-result">
                <Text>
                  {intl.formatMessage(
                    { id: form.receipt.repeat ? words.repeat : "report.received" },
                    { date: new Date(form.receipt.received_at * 1000) },
                  )}
                </Text>
              </View>
              <Text>{intl.formatMessage({ id: "report.next" })}</Text>
              {form.receipt.code == null ? (
                <Text>
                  {intl.formatMessage({
                    id: actsFor === undefined ? "report.where" : "report.voice.where",
                  })}
                </Text>
              ) : (
                <>
                  <Text>{intl.formatMessage({ id: "openReport.keep" })}</Text>
                  <Text variant="title" selectable testID="report-code">
                    {grouped(form.receipt.code)}
                  </Text>
                  <CopyButton
                    text={grouped(form.receipt.code)}
                    copy="organisation.copyCode"
                    share="openReport.shareCode"
                    onDone={() => setCopied(true)}
                  />
                </>
              )}
              <Text variant="caption" tone="muted" selectable testID="report-reference">
                {intl.formatMessage(
                  { id: "report.reference" },
                  { reportId: form.receipt.report_id },
                )}
              </Text>
              {after}
            </>
          )}
        </Panel>
      </ActionScreen>
    );
  }

  const sending = form.kind === "sending";
  const missing = missingIn(subject, draft);
  const problem = form.kind === "open" ? form.problem : null;
  const refused = (field: ReportField) =>
    problem?.kind === "report_field" && problem.field === field
      ? intl.formatMessage(messageOf(problem))
      : undefined;
  const room = complaintRoomOf(draft.explanation);
  const explanationError =
    refused("explanation") ??
    (room.kind === "over"
      ? intl.formatMessage({ id: "report.over" }, { over: room.over })
      : undefined);
  const messagesError = refused("messages");
  const goodFaithError = refused("good_faith");
  const nameError = refused("name");
  const emailError = refused("email");
  return (
    <ActionScreen
      testID="report"
      actions={
        <>
          {missing !== null && (
            <Text testID="report-missing" variant="caption" tone="muted">
              {intl.formatMessage({ id: `report.missing.${missing}` })}
            </Text>
          )}
          <PillButton
            label={intl.formatMessage({ id: "common.cancel" })}
            disabled={sending}
            onPress={leave}
          />
          <PillButton
            ref={keep("send")}
            variant="primary"
            label={intl.formatMessage({
              id: sending ? "report.sending" : lost ? "common.tryAgain" : "report.send",
            })}
            disabled={sending || missing !== null}
            onPress={() => void send()}
          />
        </>
      }
    >
      <Panel gap="lg">
        <View ref={keep("start")} tabIndex={-1}>
          <Text variant="headline" role="heading">
            {intl.formatMessage({ id: words.title })}
          </Text>
        </View>
        {actsFor}
        <Text>{intl.formatMessage({ id: words.intro })}</Text>
        <Text>{intl.formatMessage({ id: "report.danger" })}</Text>
        {words.notice !== undefined && <Text>{intl.formatMessage({ id: words.notice })}</Text>}
        {choose?.({ sending, changed: () => change({ goodFaith: false }) })}
        {messagesError !== undefined && (
          <View ref={keep("messages")} tabIndex={-1}>
            <Text>{messagesError}</Text>
          </View>
        )}
        <Choices
          testID="report-category"
          question={intl.formatMessage({ id: "report.categoryQuestion" })}
        >
          {categoriesFor(subject).map((category) => (
            <PillButton
              key={category}
              variant={draft.category === category ? "primary" : "soft"}
              active={draft.category === category}
              label={intl.formatMessage({ id: CATEGORIES[category] })}
              disabled={sending}
              onPress={() => change({ category })}
            />
          ))}
        </Choices>
        {draft.category === "child_sexual_abuse" && (
          <Text>{intl.formatMessage({ id: "report.anonymous" })}</Text>
        )}
        <Choices
          testID="report-ground"
          question={intl.formatMessage({ id: "report.groundQuestion" })}
          description={GROUNDS.map((ground) =>
            intl.formatMessage({ id: `report.groundMeans.${ground}` }),
          )}
        >
          {GROUNDS.map((ground) => (
            <PillButton
              key={ground}
              variant={draft.ground === ground ? "primary" : "soft"}
              active={draft.ground === ground}
              label={intl.formatMessage({ id: `report.ground.${ground}` })}
              disabled={sending}
              onPress={() => change({ ground })}
            />
          ))}
        </Choices>
        <TextField
          ref={keep("explanation")}
          testID="report-explanation"
          label={intl.formatMessage({ id: "report.explanation" })}
          value={draft.explanation}
          onChangeText={(explanation) => change({ explanation })}
          multiline
          disabled={sending}
          hint={
            room.kind === "left"
              ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
              : intl.formatMessage({ id: "report.explanationHint" }, { max: COMPLAINT_MAX })
          }
          {...(explanationError !== undefined && { error: explanationError })}
        />
        {draft.ground === "illegal" && (
          <View ref={keep("good_faith")} tabIndex={-1} style={{ gap: theme.space.xs }}>
            <Checkbox
              testID="report-good-faith"
              label={intl.formatMessage({ id: "report.goodFaith" })}
              checked={draft.goodFaith}
              disabled={sending}
              onChange={(goodFaith) => change({ goodFaith })}
            />
            {goodFaithError !== undefined && <Text>{goodFaithError}</Text>}
          </View>
        )}
        {asksIdentity(draft) && (
          <>
            <Text>{intl.formatMessage({ id: "report.identityWhy" })}</Text>
            <Text>{intl.formatMessage({ id: "report.identityHowLong" })}</Text>
            <TextField
              ref={keep("name")}
              testID="report-name"
              label={intl.formatMessage({ id: "report.name" })}
              value={draft.name}
              onChangeText={(name) => change({ name })}
              hint={intl.formatMessage({ id: "report.nameHint" })}
              {...(nameError !== undefined && { error: nameError })}
              autoComplete="off"
              disabled={sending}
            />
            <TextField
              ref={keep("email")}
              testID="report-email"
              label={intl.formatMessage({ id: "report.email" })}
              value={draft.email}
              onChangeText={(email) => change({ email })}
              hint={intl.formatMessage({ id: "report.emailHint" })}
              {...(emailError !== undefined && { error: emailError })}
              autoComplete="off"
              autoCapitalize="none"
              autoCorrect={false}
              spellCheck={false}
              inputMode="email"
              disabled={sending}
            />
          </>
        )}
        {problem !== null && problem.kind !== "report_field" && (
          <ProblemNotice problem={problem} testID="report-problem" />
        )}
        {lost && <Text>{intl.formatMessage({ id: lostWords })}</Text>}
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: kept === undefined ? "report.memory" : "report.stays" })}
        </Text>
      </Panel>
    </ActionScreen>
  );
}
