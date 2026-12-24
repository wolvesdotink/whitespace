import { Checkbox, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import { GoalPanel } from "./GoalPanel";
import { leaveFor } from "./leaveFor";
import { NoticePanel } from "./NoticePanel";
import { GIVEN_PATH, RECEIVE_PATH, RECEIVED_PATH } from "./routes";
import { SupportersPanel } from "./Supporters";
import { useRead } from "./useRead";
import { YearsPanel } from "./YearsPanel";

/** The account screen's way to money. A hub that takes no payments, or did not say, shows none of it. */
export function MoneyPanel({ api, disabled }: { api: AccountApi; disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer] = useRead(api.money.readReceiving);
  if (!answer?.ok || answer.value.state === "closed") return null;
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "money.accountBody" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "money.receive.title" })}
        {...linkTo(RECEIVE_PATH)}
        disabled={disabled}
      />
      {answer.value.state !== "not_begun" && (
        <PillButton
          label={intl.formatMessage({ id: "money.received.title" })}
          {...linkTo(RECEIVED_PATH)}
          disabled={disabled}
        />
      )}
      <PillButton
        label={intl.formatMessage({ id: "money.given.title" })}
        {...linkTo(GIVEN_PATH)}
        disabled={disabled}
      />
      {api.money.underWay() !== null && (
        <PillButton
          label={intl.formatMessage({ id: "money.payment.title" })}
          {...linkTo("/from-provider/support")}
          disabled={disabled}
        />
      )}
    </Panel>
  );
}

/**
 * Sets up receiving money: what it means, the statement the hub asks for
 * first, the way to the provider's pages, and how far the account is, read
 * from the hub again each time the person comes back.
 */
export function ReceiveScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const read = useCallback(async () => {
    const [receiving, own] = await Promise.all([api.money.readReceiving(), api.readProfile()]);
    if (!receiving.ok) return receiving;
    return { ok: true as const, value: { ...receiving.value, own: own.ok ? own.value : null } };
  }, [api]);
  const [answer, again] = useRead(read);
  const [country, setCountry] = useState<string | null>(null);
  const [adult, setAdult] = useState(false);
  const [notice, setNotice] = useState(false);
  const [asking, setAsking] = useState(false);
  // What the button led to, for as long as the hub gives the same state.
  const [failed, setFailed] = useState<{ problem: Problem; at: string | null } | null>(null);
  const { state, countries, own, supporters } = answer?.ok
    ? answer.value
    : { state: null, countries: [], own: null, supporters: null };
  const problem = failed?.at === state ? failed?.problem : undefined;
  const ready = country !== null && adult && notice;

  const go = async (ask: () => Promise<Outcome<string>>) => {
    setAsking(true);
    setFailed(null);
    const page = await ask();
    const left = page.ok && (await leaveFor(page.value));
    // The statement is stored, also where the provider gave no page.
    const next = await again();
    if (!left) {
      const problem = page.ok ? ({ kind: "unexpected" } as const) : page.problem;
      setFailed({ problem, at: next.ok ? next.value.state : null });
    }
    setAsking(false);
  };

  return (
    <ActionScreen
      testID="receive-money"
      back={leave}
      {...((state === "not_begun" || state === "pending" || state === "in_review") && {
        actions: (
          <>
            {state === "not_begun" && !ready && (
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "money.receive.missing" })}
              </Text>
            )}
            {state !== "in_review" && (
              <PillButton
                variant="primary"
                label={intl.formatMessage({ id: asking ? "money.opening" : "money.toProvider" })}
                disabled={asking || (state === "not_begun" && !ready)}
                onPress={() => {
                  if (state === "pending") void go(api.money.continueReceiving);
                  else if (country !== null) void go(() => api.money.startReceiving(country));
                }}
              />
            )}
            {state !== "not_begun" && (
              // The browser can be back before the hub heard from the provider.
              <PillButton
                label={intl.formatMessage({ id: "money.payment.check" })}
                disabled={asking}
                onPress={() => void again()}
              />
            )}
          </>
        ),
      })}
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "money.receive.title" })}
      </Text>
      <Panel gap="lg">
        {answer === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "money.receive.reading" })}
          </Text>
        ) : answer.ok ? (
          <>
            {answer.value.own !== null && (
              <Text tone="muted">
                {intl.formatMessage(
                  { id: "ownProfile.handle" },
                  { handle: answer.value.own.handle },
                )}
              </Text>
            )}
            <Text testID="receiving">
              {intl.formatMessage({ id: `money.receive.${answer.value.state}` })}
            </Text>
          </>
        ) : (
          <ProblemNotice
            problem={answer.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            }}
          />
        )}
        {problem !== undefined && <ProblemNotice problem={problem} testID="money-problem" />}
      </Panel>
      {state === "not_begun" && (
        <Panel gap="lg">
          <CountryChoice
            countries={countries}
            country={country}
            onChoose={setCountry}
            disabled={asking}
          />
          <Checkbox
            label={intl.formatMessage({ id: "money.adult" })}
            checked={adult}
            onChange={setAdult}
            disabled={asking}
          />
          <Checkbox
            label={intl.formatMessage({ id: "money.receive.notice" })}
            checked={notice}
            onChange={setNotice}
            disabled={asking}
          />
        </Panel>
      )}
      {/* Who has a notice can take it down also where no payments are possible. */}
      {own !== null && (state !== "closed" || own.legal_notice != null) && (
        <NoticePanel api={api} own={own} again={again} />
      )}
      {state !== null && state !== "closed" && state !== "not_begun" && (
        <>
          <PayoutsPanel
            api={api}
            disabled={asking}
            onProvider={() => void go(api.money.continueReceiving)}
          />
          <GoalPanel api={api} able={state === "enabled"} />
          {supporters !== null && <SupportersPanel {...{ api, again }} shown={supporters} />}
          <YearsPanel api={api} />
        </>
      )}
      {state !== null && state !== "closed" && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.receive.meansTitle" })}
          </Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansGift" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansProvider" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansShares" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansPublic" })}</Text>
        </Panel>
      )}
    </ActionScreen>
  );
}

/** When money leaves the provider for the person's bank, or why none does, and what left. */
function PayoutsPanel({
  api,
  disabled,
  onProvider,
}: {
  api: AccountApi;
  disabled: boolean;
  onProvider: () => void;
}) {
  const intl = useIntl();
  const [answer, again] = useRead(api.money.readPayouts);
  if (answer === null) return null;
  if (!answer.ok) {
    const label = intl.formatMessage({ id: "common.tryAgain" });
    return (
      <ProblemNotice problem={answer.problem} action={{ label, onPress: () => void again() }} />
    );
  }
  const { next, enough, payouts } = answer.value;
  return (
    <Panel gap="lg" testID="payouts">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.payouts.title" })}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: `money.payouts.${next?.wait ?? "none"}` },
          { enough: euros(intl, enough) },
        )}
      </Text>
      {typeof next?.at === "number" && (
        <Text>{intl.formatMessage({ id: "money.payouts.latest" }, { date: dateOf(next.at) })}</Text>
      )}
      {next?.wait === "bank" && (
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "money.toProvider" })}
          disabled={disabled}
          onPress={onProvider}
        />
      )}
      {payouts.map(({ id, amount, made_at, status }) => (
        <View key={id}>
          <Text>
            {intl.formatMessage(
              { id: "money.payouts.entry" },
              { amount: euros(intl, amount), date: dateOf(made_at) },
            )}
          </Text>
          <Text tone="muted">{intl.formatMessage({ id: `money.payouts.${status}` })}</Text>
        </View>
      ))}
    </Panel>
  );
}

/** Where the person lives, from the countries the hub names, by their names in the reader's language. */
function CountryChoice({
  countries,
  country,
  onChoose,
  disabled,
}: {
  countries: readonly string[];
  country: string | null;
  onChoose: (country: string) => void;
  disabled: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [choosing, setChoosing] = useState(false);
  const nameOf = useCallback(
    (code: string) => intl.formatDisplayName(code, { type: "region" }) ?? code,
    [intl],
  );
  const sorted = [...countries].sort((a, b) => nameOf(a).localeCompare(nameOf(b), intl.locale));
  return (
    <View style={{ gap: theme.space.sm, alignItems: "flex-start" }}>
      <Text>{intl.formatMessage({ id: "money.receive.country" })}</Text>
      <PillButton
        label={
          country === null
            ? intl.formatMessage({ id: "money.receive.chooseCountry" })
            : nameOf(country)
        }
        expanded={choosing}
        disabled={disabled}
        onPress={() => setChoosing(!choosing)}
      />
      {choosing && (
        <View
          testID="countries"
          style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
        >
          {sorted.map((code) => (
            <PillButton
              key={code}
              label={nameOf(code)}
              active={code === country}
              variant={code === country ? "primary" : "outline"}
              onPress={() => {
                onChoose(code);
                setChoosing(false);
              }}
            />
          ))}
        </View>
      )}
    </View>
  );
}
