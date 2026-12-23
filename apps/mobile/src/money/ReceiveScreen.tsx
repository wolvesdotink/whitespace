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
import { RECEIVE_PATH } from "./routes";
import { leaveFor, useRead } from "./useRead";

/** Where the hub lets a person receive money (`COUNTRIES` in the payments module, which decides). */
const COUNTRIES =
  "AT BE BG CA CH CY CZ DE DK EE ES FI FR GB GR HR HU IE IT LI LT LU LV MT NL NO PL PT RO SE SI SK US".split(
    " ",
  );

/** The account screen's way to money. A hub that takes no payments, or did not say, shows none of it. */
export function MoneyPanel({ api, disabled }: { api: AccountApi; disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer] = useRead(api.money.readReceiving);
  if (!answer?.ok || answer.value === "closed") return null;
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
  const [answer, again] = useRead(api.money.readReceiving);
  const [country, setCountry] = useState<string | null>(null);
  const [adult, setAdult] = useState(false);
  const [notice, setNotice] = useState(false);
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const state = answer?.ok ? answer.value : null;
  const ready = country !== null && adult && notice;

  const go = async (ask: () => Promise<Outcome<string>>) => {
    setAsking(true);
    setProblem(null);
    const page = await ask();
    if (!page.ok) setProblem(page.problem);
    else if (!(await leaveFor(page.value))) setProblem({ kind: "unexpected" });
    // The statement is stored, also where the provider gave no page.
    await again();
    setAsking(false);
  };

  return (
    <ActionScreen
      testID="receive-money"
      back={leave}
      {...((state === "not_begun" || state === "pending") && {
        actions: (
          <>
            {state === "not_begun" && !ready && (
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "money.receive.missing" })}
              </Text>
            )}
            <PillButton
              variant="primary"
              label={intl.formatMessage({ id: asking ? "money.opening" : "money.toProvider" })}
              disabled={asking || (state === "not_begun" && !ready)}
              onPress={() => {
                if (state === "pending") void go(api.money.continueReceiving);
                else if (country !== null) void go(() => api.money.startReceiving(country));
              }}
            />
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
          <Text testID="receiving">
            {intl.formatMessage({ id: `money.receive.${answer.value}` })}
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
        {problem !== null && <ProblemNotice problem={problem} testID="money-problem" />}
      </Panel>
      {state === "not_begun" && (
        <Panel gap="lg">
          <CountryChoice country={country} onChoose={setCountry} disabled={asking} />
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
      {state !== null && state !== "closed" && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.receive.meansTitle" })}
          </Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansGift" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansProvider" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansShares" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansPrivate" })}</Text>
        </Panel>
      )}
    </ActionScreen>
  );
}

/** Where the person lives, from the countries the hub opened, by their names in the reader's language. */
function CountryChoice({
  country,
  onChoose,
  disabled,
}: {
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
  const sorted = [...COUNTRIES].sort((a, b) => nameOf(a).localeCompare(nameOf(b), intl.locale));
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
