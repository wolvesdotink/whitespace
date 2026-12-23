import { Checkbox, Panel, PillButton, Text, TextField, TextLink } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { formatRate } from "../costs/format";
import { isolate } from "../i18n/isolate";
import { legalHref } from "../legal/routes";
import { type LegalText, readLegalText } from "../legal/useLegalText";
import { newCreationKey } from "../members/CreateScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi, PublicProfile } from "../session/controller";
import type { Problem } from "../session/problems";
import { centsOf, euros, inAMonth, shares } from "./amount";
import { isClosed, type Payment, type Terms } from "./api";
import { leaveFor } from "./leaveFor";
import { PaymentPart } from "./PaymentPart";
import { useRead } from "./useRead";

/** What the form offers. The hub also takes `public`, for a list that no screen shows yet. */
const VISIBILITIES = ["recipient", "unnamed"] as const;
const RHYTHMS = ["once", "monthly"] as const;

/** The way from an account's page to the form, for whom the hub says that this account can support. */
export function SupportLink({ api, profile }: { api: AccountApi; profile: PublicProfile }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { account, handle } = profile;
  const read = useCallback(() => api.money.readTerms(account), [api, account]);
  const [terms] = useRead(read, false);
  if (!terms?.ok || terms.value === null) return null;
  // In a row of its own, so that it moves no other control when the answer comes.
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton
        {...linkTo({ pathname: "/support/[handle]", params: { handle } })}
        label={intl.formatMessage({ id: "money.support" })}
      />
    </View>
  );
}

/** Gives money to the account with `handle`, and shows what became of it. */
export function SupportScreen({ api, handle }: { api: AccountApi; handle: string }) {
  const intl = useIntl();
  const leave = useLeave();
  const language = intl.locale.startsWith("de") ? "de" : "en";
  const read = useCallback(async () => {
    const profile = await api.readProfileByHandle(handle);
    if (!profile.ok) return profile;
    if (profile.value === null) return { ok: true as const, value: null };
    const [terms, legal] = await Promise.all([
      api.money.readTerms(profile.value.account),
      readLegalText("support", language),
    ]);
    if (!terms.ok) return terms;
    if (legal.kind === "error") return { ok: false as const, problem: legal.problem };
    // Without a text to agree to, the hub takes no support.
    const text = legal.kind === "ready" ? legal.text : null;
    const value = { profile: profile.value, terms: text && terms.value, text };
    return { ok: true as const, value };
  }, [api, handle, language]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok && answer.value !== null) return <Support {...{ api, again, ...answer.value }} />;
  return (
    <ActionScreen testID="support" back={leave}>
      <Panel gap="lg">
        {answer === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "accountPage.loading" })}
          </Text>
        ) : answer.ok ? (
          <Text>
            {intl.formatMessage({ id: "accountPage.missingBody" }, { handle: isolate(handle) })}
          </Text>
        ) : (
          <ProblemNotice
            problem={answer.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            }}
          />
        )}
      </Panel>
    </ActionScreen>
  );
}

/**
 * The form, or in its place the payment under way, so that somebody who comes
 * back learns what became of it before they give again.
 */
function Support({
  api,
  profile,
  terms,
  text,
  again,
}: {
  api: AccountApi;
  profile: PublicProfile;
  terms: Terms | null;
  text: LegalText | null;
  again: () => void;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const [id, setId] = useState(api.money.underWay);
  const before = useRef(id);
  const heading = useRef<FocusTarget>(null);
  // The button that led from the one to the other is gone.
  useEffect(() => {
    if (before.current !== id) focus(heading.current);
    before.current = id;
  }, [id]);
  const name = isolate(profile.display_name.trim() || `@${profile.handle}`);
  const title = (
    <View ref={heading} tabIndex={-1}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "money.give.title" }, { name })}
      </Text>
    </View>
  );
  if (terms !== null && text !== null && id === null) {
    const form = { api, recipient: profile.account, name, terms, text, title };
    return <GiveForm {...form} onLeft={setId} onChanged={again} />;
  }
  return (
    <ActionScreen
      testID="support"
      back={leave}
      {...(terms !== null && {
        actions: (
          <PillButton
            label={intl.formatMessage({ id: "money.give.another" })}
            onPress={() => setId(null)}
          />
        ),
      })}
    >
      {title}
      {terms === null && (
        <Panel>
          <Text>{intl.formatMessage({ id: "money.error.cannotReceive" })}</Text>
        </Panel>
      )}
      {id !== null && <PaymentPart api={api} id={id} />}
    </ActionScreen>
  );
}

function GiveForm({
  api,
  recipient,
  name,
  terms,
  text: legal,
  title,
  onLeft,
  onChanged,
}: {
  api: AccountApi;
  recipient: string;
  /** Isolated, to go into a sentence. */
  name: string;
  terms: Terms;
  /** What the person agrees to. */
  text: LegalText;
  title: ReactNode;
  /** This payment is under way, or nobody can pay it any more. */
  onLeft: (id: string) => void;
  /** The hub serves another text now. */
  onChanged: () => void;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const linkTo = useLinkTo();
  const [text, setText] = useState("");
  const [visibility, setVisibility] = useState<(typeof VISIBILITIES)[number]>("recipient");
  const [monthly, setMonthly] = useState(false);
  const [adult, setAdult] = useState(false);
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [warned, setWarned] = useState(false);
  // The same content goes out under the same id, so a repeat after a lost
  // answer makes no second payment.
  const attempt = useRef<Payment | null>(null);
  // The one put away for this form, if its end is not known.
  const [earlier] = useState(api.money.underWay);
  const [here] = useState(() => new AbortController());
  useEffect(() => () => here.abort(), [here]);
  const typed = centsOf(text);
  const { minimum, maximum, commission } = terms;
  const amount = typed !== null && typed >= minimum && typed <= maximum ? typed : null;
  const limits = { minimum: euros(intl, minimum), maximum: euros(intl, maximum) };
  const wrong = amount === null && text.trim() !== "";

  const give = async (cents: number) => {
    const last = attempt.current;
    const now = api.money.underWay();
    // Another tab began one meanwhile.
    if (now !== null && now !== earlier && now !== last?.id) return onLeft(now);
    const chosen = { recipient, amount: cents, visibility, monthly };
    const same =
      last?.amount === cents && last.visibility === visibility && last.monthly === monthly;
    const fresh = { id: newCreationKey(), terms: api.money.versionOf(legal) };
    const payment = same ? last : { ...fresh, ...chosen };
    attempt.current = payment;
    setAsking(true);
    setProblem(null);
    const page = await api.money.pay(payment);
    setAsking(false);
    if (here.signal.aborted) return;
    if (!page.ok && isClosed(page.problem)) onLeft(payment.id);
    else if (!page.ok) {
      setProblem(page.problem);
      if (page.problem.kind === "payment" && page.problem.code === "terms_not_current") {
        attempt.current = null;
        onChanged();
      }
    } else if (api.money.underWay() !== payment.id && !warned) {
      // The next press leaves.
      setWarned(true);
      setProblem({ kind: "payment", code: "not_kept" });
    } else if (await leaveFor(page.value)) onLeft(payment.id);
    else setProblem({ kind: "unexpected" });
  };

  const { kept, left } = shares(amount ?? 0, commission);
  return (
    <ActionScreen
      testID="support"
      back={leave}
      actions={
        <>
          {problem !== null && <ProblemNotice problem={problem} testID="money-problem" />}
          {(amount === null || !adult) && (
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "money.give.missing" })}
            </Text>
          )}
          <Text>
            {intl.formatMessage(
              { id: "money.give.terms" },
              {
                terms: (words: ReactNode[]) => (
                  <TextLink key="terms" {...linkTo(legalHref("support"))}>
                    {words.join("")}
                  </TextLink>
                ),
              },
            )}
          </Text>
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: asking ? "money.opening" : "money.toProvider" })}
            disabled={amount === null || !adult}
            onPress={() => {
              if (amount !== null && !asking) void give(amount);
            }}
          />
        </>
      }
    >
      {title}
      <Panel gap="lg">
        {earlier !== null && <Text>{intl.formatMessage({ id: "money.give.earlier" })}</Text>}
        <Text>{intl.formatMessage({ id: "money.give.gift" }, { name })}</Text>
        <TextField
          testID="amount"
          label={intl.formatMessage({ id: "money.give.amount" })}
          value={text}
          onChangeText={setText}
          inputMode="decimal"
          autoComplete="off"
          hint={intl.formatMessage({ id: "money.give.limits" }, limits)}
          {...(wrong && { error: intl.formatMessage({ id: "money.give.outside" }, limits) })}
          disabled={asking}
        />
        {amount !== null && (
          <Text testID="shares">
            {intl.formatMessage(
              { id: "money.give.shares" },
              {
                name,
                amount: euros(intl, amount),
                kept: euros(intl, kept),
                left: euros(intl, left),
                rate: formatRate(intl, commission),
              },
            )}
          </Text>
        )}
        <Choices testID="rhythm" question={intl.formatMessage({ id: "money.give.often" })}>
          {RHYTHMS.map((choice) => (
            <PillButton
              key={choice}
              label={intl.formatMessage({ id: `money.give.${choice}` })}
              variant={monthly === (choice === "monthly") ? "primary" : "outline"}
              active={monthly === (choice === "monthly")}
              disabled={asking}
              onPress={() => setMonthly(choice === "monthly")}
            />
          ))}
        </Choices>
        {monthly && amount !== null && (
          <Text testID="monthly-means">
            {intl.formatMessage(
              { id: "money.give.monthlyMeans" },
              { amount: euros(intl, amount), next: inAMonth() },
            )}
          </Text>
        )}
        <Choices
          testID="visibility"
          question={intl.formatMessage({ id: "money.give.who" }, { name })}
          description={[intl.formatMessage({ id: `money.give.${visibility}Means` }, { name })]}
        >
          {VISIBILITIES.map((choice) => (
            <PillButton
              key={choice}
              label={intl.formatMessage({ id: `money.give.${choice}` })}
              variant={visibility === choice ? "primary" : "outline"}
              active={visibility === choice}
              disabled={asking}
              onPress={() => setVisibility(choice)}
            />
          ))}
        </Choices>
        <Checkbox
          label={intl.formatMessage({ id: "money.adult" })}
          checked={adult}
          onChange={setAdult}
          disabled={asking}
        />
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "money.give.provider" })}
        </Text>
      </Panel>
    </ActionScreen>
  );
}
