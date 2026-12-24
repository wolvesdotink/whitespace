import { PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { formatRate } from "../costs/format";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { LegalBody } from "../legal/LegalScreen";
import { type LegalState, type LegalText, useLegalText } from "../legal/useLegalText";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { DecisionsPage } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { euros, shares } from "./amount";
import type { MonthlySupport } from "./api";
import { type Other, otherName } from "./other";
import { SidePanel, useList } from "./SupportLists";
import { useRead } from "./useRead";

type ReadText = () => Promise<Outcome<LegalText>>;

const WORDS = {
  title: "money.monthly.title",
  intro: "money.monthly.intro",
  empty: "money.monthly.empty",
  rule: null,
  loading: "money.monthly.loading",
  more: "money.monthly.more",
  loadingMore: "money.monthly.loadingMore",
} as const;

/** What this account gives each month: how each support stands, and the way to stop it. */
export function MonthlyScreen({ api }: { api: AccountApi }) {
  const list = useList(api, api.money.readMonthly, (support: MonthlySupport) => support.recipient);
  return (
    <DecisionsPage list={list} words={WORDS} testID="monthly">
      {({ id, payment, other, project }) => (
        <MonthlyPanel
          key={id}
          {...{ api, support: payment }}
          other={other ?? project}
          onChanged={(now) => list.update(id, (entry) => ({ ...entry, payment: now }))}
        />
      )}
    </DecisionsPage>
  );
}

function MonthlyPanel({
  api,
  support,
  other,
  onChanged,
}: {
  api: AccountApi;
  support: MonthlySupport;
  other: Other;
  onChanged: (now: MonthlySupport) => void;
}) {
  const intl = useIntl();
  const { id, amount, commission_basis_points: commission } = support;
  const price = euros(intl, amount);
  const { confirming, ask, cancel, close, trigger } = useConfirmation();
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const stands = useRef<FocusTarget>(null);
  const acted = useRef(false);
  // The button the person pressed is gone, and here stands what it did.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each answer of the hub is a new `support`.
  useEffect(() => {
    if (acted.current) focus(stands.current);
    acted.current = false;
  }, [support]);
  const refused = useRef<FocusTarget>(null);
  // While the terms are read anew, the button that was refused is gone too.
  useEffect(() => {
    if (problem !== null) focus(refused.current);
  }, [problem]);
  const change = async (request: Promise<Outcome<MonthlySupport>>) => {
    setAsking(true);
    setProblem(null);
    const answer = await request;
    setAsking(false);
    if (!answer.ok) return setProblem(answer.problem);
    acted.current = true;
    close();
    onChanged(answer.value);
  };
  const readAgreed = useCallback(() => api.money.readAgreed(id), [api, id]);
  const runs = support.state === "active" || support.state === "charge_failed";
  const notice = problem && <ProblemNotice problem={problem} />;
  const name = other ? isolate(otherName(other, intl)) : intl.formatMessage(DELETED);
  return (
    <SidePanel
      testID="monthly-support"
      title={intl.formatMessage({ id: "money.monthly.heading" }, { price })}
      other={other}
      nobody={DELETED.id}
    >
      <View ref={stands} tabIndex={-1} testID="monthly-state">
        <Text>{monthlyState(intl, support)}</Text>
      </View>
      {runs && (
        <Text>
          {intl.formatMessage(
            { id: "money.monthly.commission" },
            {
              kept: euros(intl, shares(amount, commission).kept),
              rate: formatRate(intl, commission),
            },
          )}
        </Text>
      )}
      {runs && support.goal === "ended" && (
        <Text>{intl.formatMessage({ id: "money.monthly.goalEnded" })}</Text>
      )}
      {runs && support.terms_changed_at != null && (
        <NewTerms readAgreed={readAgreed}>
          <CurrentText
            busy={asking}
            onAgree={(text) => change(api.money.agreeMonthly(id, api.money.versionOf(text)))}
          />
          {!confirming && notice && (
            <View ref={refused} tabIndex={-1} testID="refused-yes">
              {notice}
            </View>
          )}
        </NewTerms>
      )}
      {runs && !confirming && (
        <PillButton
          ref={trigger}
          label={intl.formatMessage({ id: NAMED_LABELS.stopMonthly.label })}
          name={intl.formatMessage({ id: NAMED_LABELS.stopMonthly.name }, { price, name })}
          disabled={asking}
          onPress={() => {
            setProblem(null);
            ask();
          }}
        />
      )}
      {runs && confirming && (
        <Confirm
          question={intl.formatMessage({ id: "money.monthly.stopConfirm" }, { price })}
          confirmLabel={intl.formatMessage({ id: "money.monthly.stop" })}
          // "Cancel" beside "Stop" would leave open which of the two ends the support.
          cancelLabel={intl.formatMessage({ id: "common.back" })}
          onConfirm={() => void change(api.money.stopMonthly(id))}
          onCancel={cancel}
          busy={asking}
          refused={notice}
          inScroll
        />
      )}
    </SidePanel>
  );
}

const DELETED = { id: "money.list.deleted" } as const;

/** How a monthly support stands, why it ended, and what is or is not charged any more. */
function monthlyState(intl: IntlShape, support: MonthlySupport): string {
  const { state, next_charge_at, ended_at, end_reason, last_paid_at } = support;
  if (state === "charge_failed") return intl.formatMessage({ id: "money.monthly.charge_failed" });
  if (state === "active") {
    if (next_charge_at == null) return intl.formatMessage({ id: "money.monthly.first" });
    const id = support.terms_changed_at == null ? "money.monthly.active" : "money.monthly.unagreed";
    return intl.formatMessage({ id }, { date: dateOf(next_charge_at) });
  }
  const stopped = end_reason === "giver";
  const lines = [
    intl.formatMessage(
      { id: stopped ? "money.monthly.stopped" : "money.monthly.over" },
      { date: dateOf(ended_at ?? 0) },
    ),
  ];
  if (end_reason != null && !stopped) {
    lines.push(intl.formatMessage({ id: `money.monthly.why.${end_reason}` }));
  }
  lines.push(intl.formatMessage({ id: `money.monthly.${state}` }));
  // Until the provider confirmed the end, the hub may not know of the last one yet.
  if (stopped && state === "ended" && last_paid_at != null) {
    lines.push(intl.formatMessage({ id: "money.monthly.last" }, { date: dateOf(last_paid_at) }));
  }
  return lines.join(" ");
}

/**
 * What becomes of a support whose terms changed, the new text and the one
 * the person agreed to. The button to agree stands below the new text alone.
 */
function NewTerms({ children, readAgreed }: { children: ReactNode; readAgreed: ReadText }) {
  const intl = useIntl();
  return (
    <>
      <Text>{intl.formatMessage({ id: "money.monthly.terms" })}</Text>
      <Opener label={intl.formatMessage({ id: "money.monthly.readTerms" })}>{children}</Opener>
      <Opener label={intl.formatMessage({ id: "money.monthly.readAgreed" })}>
        <AgreedText read={readAgreed} />
      </Opener>
    </>
  );
}

/** A button that shows and hides `children` in place, which read what they need once they show. */
function Opener({ label, children }: { label: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <PillButton label={label} expanded={open} onPress={() => setOpen(!open)} />
      {open && children}
    </>
  );
}

/** The text the hub serves now, and `onAgree` with it. After a refusal that is another one. */
function CurrentText({
  busy,
  onAgree,
}: {
  busy: boolean;
  onAgree: (text: LegalText) => Promise<void>;
}) {
  const intl = useIntl();
  const { state, retry } = useLegalText("support");
  if (state.kind !== "ready") return <NoText state={state} retry={retry} />;
  return (
    <>
      <LegalBody text={state.text} />
      <PillButton
        label={intl.formatMessage({ id: "money.monthly.agree" })}
        disabled={busy}
        onPress={() => void onAgree(state.text).then(retry)}
      />
    </>
  );
}

function AgreedText({ read }: { read: ReadText }) {
  const [answer, again] = useRead(read, false);
  if (answer?.ok) return <LegalBody text={answer.value} agreed />;
  const state = answer ? ({ kind: "error", ...answer } as const) : ({ kind: "loading" } as const);
  return <NoText state={state} retry={() => void again()} />;
}

/** What stands in place of a text that is not there. */
function NoText({
  state,
  retry,
}: {
  state: Exclude<LegalState, { kind: "ready" }>;
  retry: () => void;
}) {
  const intl = useIntl();
  if (state.kind === "error") {
    const action = { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry };
    return <ProblemNotice problem={state.problem} action={action} />;
  }
  const id = state.kind === "loading" ? "legal.loading" : "legal.noSupport";
  return <Text aria-live="polite">{intl.formatMessage({ id })}</Text>;
}
