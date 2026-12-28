import { Checkbox, Panel, PillButton, Text, TextField, TextLink } from "@whitespace/ui";
import type { Href } from "expo-router";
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
import type { AccountApi, Outcome } from "../session/controller";
import { type Problem, pageRefusal } from "../session/problems";
import { centsOf, euros, inAMonth, shares } from "./amount";
import {
  isClosed,
  type MonthlySupport,
  type Payment,
  type Raised,
  type Receiver,
  type Terms,
} from "./api";
import { type Divided, DividedPart, readDivided } from "./Divided";
import { FundPart } from "./Fund";
import { leaveFor } from "./leaveFor";
import { PaymentPart } from "./PaymentPart";
import { useRead } from "./useRead";

/** What the form offers, `public` only for who shows who supports them. */
const VISIBILITIES = ["recipient", "unnamed", "public"] as const;
const RHYTHMS = ["once", "monthly"] as const;

const NOTHING = { ok: true, value: null } as const;

/**
 * The way from a page to the form at `href`, where the hub says that this
 * account can support them. `of` is an account or, with `project`, a project,
 * or `null` on the cost page, for the platform.
 */
export function SupportLink({
  api,
  of,
  project = false,
  href,
}: {
  api: AccountApi;
  of: string | null;
  project?: boolean;
  href: Href;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const read = useCallback(
    () => (project && of !== null ? api.money.readProjectTerms(of) : api.money.readTerms(of)),
    [api, of, project],
  );
  const [terms] = useRead(read, false);
  if (!terms?.ok || terms.value === null) return null;
  // In a row of its own, so that it moves no other control when the answer comes.
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton
        {...linkTo(href)}
        label={intl.formatMessage({
          id: of === null ? "money.platform.title" : "money.support",
        })}
      />
    </View>
  );
}

/** Who gets a gift. The platform has no goal. */
type Kind = "person" | "organisation" | "project" | "platform";
/** The platform has the app's own name for it, so none here. */
type Payee = { readonly to: Receiver; readonly name: string | null; readonly kind: Kind };

const WORDS = {
  person: "money.give",
  organisation: "money.organisation",
  project: "money.project",
  platform: "money.give",
} as const;

/** Who `of` is, a handle or the id of an organisation or a project, or `null` if others see nobody there. */
async function readPayee(api: AccountApi, kind: Kind, of: string): Promise<Outcome<Payee | null>> {
  if (kind === "platform") return { ok: true, value: { to: { platform: true }, name: null, kind } };
  if (kind !== "person") {
    const page = await (kind === "project" ? api.projects : api.organisations).readPublicPage(of);
    const to = kind === "project" ? { project: of } : { recipient: of };
    if (page.ok) return { ok: true, value: { to, name: page.value.name, kind } };
    return pageRefusal(page.problem) === "not_found" ? NOTHING : page;
  }
  const profile = await api.readProfileByHandle(of);
  if (!profile.ok) return profile;
  if (profile.value === null) return NOTHING;
  const { account, display_name, handle } = profile.value;
  const name = display_name.trim() || `@${handle}`;
  return { ok: true, value: { to: { recipient: account }, name, kind } };
}

/**
 * Gives money to the person with the handle `of`, to the organisation or
 * project with this id or to the platform, and shows what became of it.
 */
export function SupportScreen({
  api,
  kind,
  of = "",
}: {
  api: AccountApi;
  kind: Kind;
  /** Nothing for the platform. */
  of?: string;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const language = intl.locale.startsWith("de") ? "de" : "en";
  const read = useCallback(async () => {
    const payee = await readPayee(api, kind, of);
    if (!payee.ok) return payee;
    if (payee.value === null) return NOTHING;
    const { to } = payee.value;
    const account = accountOf(to);
    const raiser = "project" in to ? to.project : account;
    const [terms, legal, raised] = await Promise.all([
      "project" in to ? readDivided(api, to.project) : api.money.readTerms(account),
      readLegalText("support", language),
      raiser !== null ? api.money.readRaised(raiser) : NOTHING,
    ]);
    if (!terms.ok) return terms;
    if (legal.kind === "error") return { ok: false as const, problem: legal.problem };
    // Without a text to agree to, the hub takes no support.
    const text = legal.kind === "ready" ? legal.text : null;
    const value = { payee: payee.value, terms: text && terms.value, text, raised };
    return { ok: true as const, value };
  }, [api, kind, of, language]);
  const [answer, again] = useRead(read, false);
  if (answer?.ok && answer.value !== null) return <Support {...{ api, again, ...answer.value }} />;
  return (
    <ActionScreen testID="support" back={leave}>
      <Panel gap="lg">
        <HandleNotice
          {...{ answer, again }}
          kind={kind === "platform" ? "person" : kind}
          handle={of}
        />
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
  payee,
  terms,
  text,
  raised,
  again,
}: {
  api: AccountApi;
  payee: Payee;
  terms: (Terms & { divided?: Divided | null }) | null;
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
    payee.name === null ? intl.formatMessage({ id: "money.platform.name" }) : isolate(payee.name);
  const title = (
    <View ref={heading} tabIndex={-1}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "money.give.title" }, { name })}
      </Text>
    </View>
  );
  if (terms !== null && text !== null && id === null && raised.ok) {
    const goal = raised.value?.goal ?? null;
    // Nothing stands here for a fund that gets nothing and never did.
    const fund = terms.divided?.fund_record;
    const form = { api, payee, name, terms, text, goal, title };
    return (
      <GiveForm {...form} onLeft={setId} onChanged={again}>
        {payee.kind === "project" && <DividedPart divided={terms.divided ?? null} />}
        {fund && (fund.purpose !== "" || fund.entries.length > 0) && <FundPart record={fund} />}
      </GiveForm>
    );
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
              id: payee.kind === "platform" ? "money.platform.closed" : "money.error.cannotReceive",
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

/** More pages than one person's monthly support fills; a hub that sends more is broken. */
const MOST_PAGES = 50;

/** What this account gives `to` each month by now, in euro cents. */
async function givenMonthly(api: AccountApi, to: Receiver): Promise<Outcome<number>> {
  let cents = 0;
  let cursor: string | null = null;
  for (let pages = 0; pages < MOST_PAGES; pages += 1) {
    const page: Awaited<ReturnType<typeof api.money.readMonthly>> =
      await api.money.readMonthly(cursor);
    if (!page.ok) return page;
    for (const { amount, state, ...support } of page.value.items) {
      if (isFor(support, to) && (state === "active" || state === "charge_failed")) cents += amount;
    }
    cursor = page.value.nextCursor;
    if (cursor === null) return { ok: true, value: cents };
  }
  return { ok: false, problem: { kind: "server" } };
}

const accountOf = (to: Receiver) => ("recipient" in to ? to.recipient : null);

function isFor(support: Pick<MonthlySupport, "recipient" | "project" | "platform">, to: Receiver) {
  if ("platform" in to) return support.platform;
  return "project" in to ? support.project === to.project : support.recipient === to.recipient;
}

/** Says that a monthly support for the same one runs, since another adds to it and replaces nothing. */
function RunningAlready({ api, to, name }: { api: AccountApi; to: Receiver; name: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const read = useCallback(() => givenMonthly(api, to), [api, to]);
  const [cents, again] = useRead(read, false);
  if (cents === null) return null;
  if (!cents.ok) {
    const action = {
      label: intl.formatMessage({ id: "common.tryAgain" }),
      onPress: () => void again(),
    };
    return <ProblemNotice problem={cents.problem} action={action} />;
  }
  if (cents.value === 0) return null;
  return (
    <View testID="runs-already" style={{ alignItems: "flex-start" }}>
      <Text>
        {intl.formatMessage(
          { id: "money.give.runsAlready" },
          { name, price: euros(intl, cents.value) },
        )}
      </Text>
      <PillButton
        label={intl.formatMessage({ id: "money.monthly.title" })}
        {...linkTo("/support-monthly")}
      />
    </View>
  );
}

function GiveForm({
  api,
  payee: { to, kind },
  name,
  terms,
  text: legal,
  goal,
  title,
  children,
  onLeft,
  onChanged,
}: {
  api: AccountApi;
  payee: Payee;
  /** Isolated, to go into a sentence. */
  name: string;
  terms: Terms;
  /** What the person agrees to. */
  text: LegalText;
  /** What the recipient collects money for, as others see it. */
  goal: Raised["goal"];
  title: ReactNode;
  /** What else the person reads before they say who learns of the gift. */
  children?: ReactNode;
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
    kind === "platform" ? "unnamed" : "recipient",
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
    const chosen = { to, amount: cents, visibility, monthly, goal: id };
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
  // Of an organisation all owners read who gave, of a project all members.
  const learns = WORDS[kind];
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
              { id: kind === "platform" ? "money.platform.shares" : "money.give.shares" },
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
        {monthly && <RunningAlready {...{ api, to, name }} />}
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
        {children}
        {kind === "platform" ? (
          <Text>{intl.formatMessage({ id: "money.platform.unnamed" })}</Text>
        ) : (
          <Choices
            testID="visibility"
            question={intl.formatMessage({ id: `${learns}.who` }, { name })}
            description={[
              intl.formatMessage(
                { id: `${learns}.${visibility}Means` },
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
