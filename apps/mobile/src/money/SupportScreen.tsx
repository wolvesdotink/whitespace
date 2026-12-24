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
import { HandleNotice } from "../people/HandleNotice";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome, PublicProfile } from "../session/controller";
import type { Problem } from "../session/problems";
import { centsOf, euros, inAMonth, shares } from "./amount";
import { isClosed, type Payment, type Raised, type Terms } from "./api";
import { leaveFor } from "./leaveFor";
import { PaymentPart } from "./PaymentPart";
import { PLATFORM_PATH } from "./routes";
import { useRead } from "./useRead";

/** What the form offers, `public` only for an account that shows who supports it. */
const VISIBILITIES = ["recipient", "unnamed", "public"] as const;
const RHYTHMS = ["once", "monthly"] as const;

const NOTHING = { ok: true, value: null } as const;

/**
 * The way from an account's page to the form, for whom the hub says that this
 * account can support, or from the cost page to the platform's, for `null`.
 */
export function SupportLink({ api, profile }: { api: AccountApi; profile: PublicProfile | null }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const account = profile?.account ?? null;
  const read = useCallback(() => api.money.readTerms(account), [api, account]);
  const [terms] = useRead(read, false);
  if (!terms?.ok || terms.value === null) return null;
  // In a row of its own, so that it moves no other control when the answer comes.
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton
        {...linkTo(
          profile === null
            ? PLATFORM_PATH
            : { pathname: "/support/[handle]", params: { handle: profile.handle } },
        )}
        label={intl.formatMessage({
          id: profile === null ? "money.platform.title" : "money.support",
        })}
      />
    </View>
  );
}

/**
 * Gives money to the account with `handle`, or to the platform for `null`, and
 * shows what became of it.
 */
export function SupportScreen({ api, handle }: { api: AccountApi; handle: string | null }) {
  const intl = useIntl();
  const leave = useLeave();
  const language = intl.locale.startsWith("de") ? "de" : "en";
  const read = useCallback(async () => {
    const profile = handle === null ? NOTHING : await api.readProfileByHandle(handle);
    if (!profile.ok) return profile;
    if (profile.value === null && handle !== null) return NOTHING;
    const account = profile.value?.account ?? null;
    const [terms, legal, raised] = await Promise.all([
      api.money.readTerms(account),
      readLegalText("support", language),
      account === null ? NOTHING : api.money.readRaised(account),
    ]);
    if (!terms.ok) return terms;
    if (legal.kind === "error") return { ok: false as const, problem: legal.problem };
    // Without a text to agree to, the hub takes no support.
    const text = legal.kind === "ready" ? legal.text : null;
    const value = { profile: profile.value, terms: text && terms.value, text, raised };
    return { ok: true as const, value };
  }, [api, handle, language]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok && answer.value !== null) return <Support {...{ api, again, ...answer.value }} />;
  return (
    <ActionScreen testID="support" back={leave}>
      <Panel gap="lg">
        <HandleNotice {...{ answer, again }} handle={handle ?? ""} />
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
  raised,
  again,
}: {
  api: AccountApi;
  /** `null` for the platform. */
  profile: PublicProfile | null;
  terms: Terms | null;
  text: LegalText | null;
  raised: Outcome<Raised | null>;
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
  const name =
    profile === null
      ? intl.formatMessage({ id: "money.platform.name" })
      : isolate(profile.display_name.trim() || `@${profile.handle}`);
  const title = (
    <View ref={heading} tabIndex={-1}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "money.give.title" }, { name })}
      </Text>
    </View>
  );
  if (terms !== null && text !== null && id === null && raised.ok) {
    const goal = raised.value?.goal ?? null;
    const form = { api, recipient: profile?.account ?? null, name, terms, text, goal, title };
    return <GiveForm {...form} onLeft={setId} onChanged={again} />;
  }
  return (
    <ActionScreen
      testID="support"
      back={leave}
      {...(terms !== null &&
        id !== null && {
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
          <Text>
            {intl.formatMessage({
              id: profile === null ? "money.platform.closed" : "money.error.cannotReceive",
            })}
          </Text>
        </Panel>
      )}
      {terms !== null && id === null && !raised.ok && (
        <Panel>
          <ProblemNotice
            problem={raised.problem}
            action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: again }}
          />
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
  goal,
  title,
  onLeft,
  onChanged,
}: {
  api: AccountApi;
  /** `null` for the platform. The hub shows nobody who gives to it. */
  recipient: string | null;
  /** Isolated, to go into a sentence. */
  name: string;
  terms: Terms;
  /** What the person agrees to. */
  text: LegalText;
  /** What the recipient collects money for, as others see it. */
  goal: Raised["goal"];
  title: ReactNode;
  /** This payment is under way, or nobody can pay it any more. */
  onLeft: (id: string) => void;
  /** The hub serves another text now, or the goal ended. */
  onChanged: () => void;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const linkTo = useLinkTo();
  const [text, setText] = useState("");
  const [visibility, setVisibility] = useState<(typeof VISIBILITIES)[number]>(
    recipient === null ? "unnamed" : "recipient",
  );
  const [monthly, setMonthly] = useState(false);
  const [towards, setTowards] = useState(true);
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
    const id = towards && goal ? goal.id : null;
    const chosen = { recipient, amount: cents, visibility, monthly, goal: id };
    const same =
      last?.amount === cents &&
      last.visibility === visibility &&
      last.monthly === monthly &&
      last.goal === id;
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
      const code = page.problem.kind === "payment" && page.problem.code;
      if (code === "terms_not_current" || code === "goal_ended") {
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
              { id: recipient === null ? "money.platform.shares" : "money.give.shares" },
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
        {terms.monthly && (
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
        )}
        {monthly && amount !== null && (
          <Text testID="monthly-means">
            {intl.formatMessage(
              { id: "money.give.monthlyMeans" },
              { amount: euros(intl, amount), next: inAMonth() },
            )}
          </Text>
        )}
        {goal && (
          <Choices
            testID="towards"
            question={intl.formatMessage({ id: "money.give.goal" })}
            description={[
              intl.formatMessage(
                { id: "money.give.goalFor" },
                { name, amount: euros(intl, goal.amount) },
              ),
              goal.words,
              intl.formatMessage({ id: "money.give.goalMeans" }, { name }),
              ...(monthly && towards
                ? [intl.formatMessage({ id: "money.give.goalMonthly" }, { name })]
                : []),
            ]}
          >
            {[true, false].map((choice) => (
              <PillButton
                key={`${choice}`}
                label={intl.formatMessage({ id: choice ? "money.yes" : "money.no" })}
                variant={towards === choice ? "primary" : "outline"}
                active={towards === choice}
                disabled={asking}
                onPress={() => setTowards(choice)}
              />
            ))}
          </Choices>
        )}
        {recipient === null ? (
          <Text>{intl.formatMessage({ id: "money.platform.unnamed" })}</Text>
        ) : (
          <Choices
            testID="visibility"
            question={intl.formatMessage({ id: "money.give.who" }, { name })}
            description={[
              intl.formatMessage(
                { id: `money.give.${visibility}Means` },
                { name, goal: goal ? "yes" : "no" },
              ),
              intl.formatMessage({ id: "money.give.operator" }),
            ]}
          >
            {VISIBILITIES.filter((choice) => choice !== "public" || terms.supporters).map(
              (choice) => (
                <PillButton
                  key={choice}
                  label={intl.formatMessage({ id: `money.give.${choice}` })}
                  variant={visibility === choice ? "primary" : "outline"}
                  active={visibility === choice}
                  disabled={asking}
                  onPress={() => setVisibility(choice)}
                />
              ),
            )}
          </Choices>
        )}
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
