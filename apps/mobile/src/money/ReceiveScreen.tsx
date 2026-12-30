import type { MessageId } from "@whitespace/i18n";
import { Checkbox, LinkRow, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { RowSection } from "../components/RowSection";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { isPublic, type Organisation } from "../organisations/api";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { ReceivingApi } from "./api";
import { GoalPanel } from "./GoalPanel";
import { leaveToReceive } from "./leaveFor";
import { NewDevice, useNewUntil } from "./NewDevice";
import { NoticePanel } from "./NoticePanel";
import {
  GIVEN_PATH,
  organisationMoneyHref,
  organisationSupportHref,
  RECEIVE_PATH,
  RECEIVED_PATH,
  UNDER_WAY_HREF,
} from "./routes";
import { SupportersPanel } from "./Supporters";
import { useRead } from "./useRead";
import { useReceiving } from "./useReceiving";
import { YearsPanel } from "./YearsPanel";

/** The account screen's way to money. A hub that takes no payments, or did not say, shows none of it. */
export function MoneySection({ api, disabled }: { api: AccountApi; disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer] = useRead(api.money.readReceiving);
  if (!answer?.ok || answer.value.state === "closed") return null;
  return (
    <RowSection title={intl.formatMessage({ id: "money.title" })}>
      <LinkRow
        icon="wallet"
        title={intl.formatMessage({ id: "money.receive.title" })}
        {...linkTo(RECEIVE_PATH)}
        disabled={disabled}
      />
      {answer.value.state !== "not_begun" && (
        <LinkRow
          icon="download"
          title={intl.formatMessage({ id: "money.received.title" })}
          {...linkTo(RECEIVED_PATH)}
          disabled={disabled}
        />
      )}
      <LinkRow
        icon="heart"
        title={intl.formatMessage({ id: "money.given.title" })}
        {...linkTo(GIVEN_PATH)}
        disabled={disabled}
      />
      {api.money.underWay() !== null && (
        <LinkRow
          icon="refresh"
          title={intl.formatMessage({ id: "money.payment.title" })}
          {...linkTo(UNDER_WAY_HREF)}
          disabled={disabled}
        />
      )}
    </RowSection>
  );
}

/**
 * An owner's way to the money of an organisation. Nothing stands here while
 * the hub takes no payments, and before the page is public, without which
 * nobody can begin.
 */
export function OrganisationMoney({ api, page }: { api: AccountApi; page: Organisation }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const money = useReceiving(api, page.id);
  const [answer] = useRead(money.readReceiving);
  if (!answer?.ok || answer.value.state === "closed") return null;
  const begun = answer.value.state !== "not_begun";
  if (!begun && !isPublic(page)) return null;
  return (
    <Panel gap="lg" testID="organisation-money">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.title" })}
      </Text>
      <Text>
        {intl.formatMessage({
          id: answer.value.onlyPays ? "money.organisation.bodyToPay" : "money.organisation.body",
        })}
      </Text>
      <PillButton
        label={intl.formatMessage({ id: "money.receive.title" })}
        {...linkTo(organisationMoneyHref(page.id))}
      />
      {begun && (
        <PillButton
          label={intl.formatMessage({ id: "money.organisation.received" })}
          {...linkTo(organisationSupportHref(page.id))}
        />
      )}
    </Panel>
  );
}

/** Whom the page is about: the own profile, or the name of the organisation and whether its page is hidden. */
async function readPage(api: AccountApi, organisation: string | undefined) {
  if (organisation === undefined) {
    const own = await api.readProfile();
    const profile = own.ok ? own.value : null;
    return { own: profile, name: profile?.handle, isHidden: false };
  }
  const page = await api.organisations.read(organisation);
  return page.ok
    ? { own: null, name: page.value.name, isHidden: !isPublic(page.value) }
    : { own: null, name: undefined, isHidden: false };
}

/**
 * Sets up receiving money, for the account or for an organisation it owns:
 * what it means, the statement the hub asks for first, the way to the
 * provider's pages, and how far the setup is, read from the hub again each
 * time the person comes back. The words about money at the provider say
 * "you" to an organisation too, and the page says so.
 */
export function ReceiveScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: string | undefined;
}) {
  const intl = useIntl();
  const leave = useLeave(organisation === undefined ? "/account" : `/organisation/${organisation}`);
  const money = useReceiving(api, organisation);
  const read = useCallback(async () => {
    const [receiving, page] = await Promise.all([
      money.readReceiving(),
      readPage(api, organisation),
    ]);
    return receiving.ok ? { ok: true as const, value: { ...receiving.value, ...page } } : receiving;
  }, [api, money, organisation]);
  const [answer, again] = useRead(read);
  const [country, setCountry] = useState<string | null>(null);
  const [adult, setAdult] = useState(false);
  const [notice, setNotice] = useState(false);
  const [asking, setAsking] = useState(false);
  // What the button led to, for as long as the hub gives the same state.
  const [failed, setFailed] = useState<{ problem: Problem; at: string | null } | null>(null);
  const onlyPays = answer?.ok === true && answer.value.onlyPays === true;
  const { state, countries, own, supporters, isHidden } = answer?.ok
    ? answer.value
    : { state: null, countries: [], own: null, supporters: null, isHidden: false };
  const problem = failed?.at === state ? failed?.problem : undefined;
  const ready = country !== null && adult && notice;
  const newUntil = useNewUntil(api);
  const words = organisation === undefined ? "money.receive" : "money.organisation";

  const go = async (ask: () => Promise<Outcome<string>>) => {
    setAsking(true);
    setFailed(null);
    const page = await ask();
    const left = page.ok && (await leaveToReceive(page.value, organisation));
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
      {...(((state === "not_begun" && newUntil === null) ||
        state === "pending" ||
        state === "in_review") && {
        actions: (
          <>
            {state === "not_begun" && !ready && (
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "money.receive.missing" })}
              </Text>
            )}
            {state !== "in_review" && newUntil === null && (
              <PillButton
                variant="primary"
                label={intl.formatMessage({ id: asking ? "money.opening" : "money.toProvider" })}
                disabled={asking || (state === "not_begun" && !ready)}
                onPress={() => {
                  if (state === "pending") void go(money.continueReceiving);
                  else if (country !== null) void go(() => money.startReceiving(country));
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
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "money.receive.title" })}
      </Text>
      <Panel gap="lg">
        {answer === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "money.receive.reading" })}
          </Text>
        ) : answer.ok ? (
          <>
            {answer.value.name !== undefined && (
              <Text tone="muted">
                {organisation === undefined
                  ? intl.formatMessage({ id: "ownProfile.handle" }, { handle: answer.value.name })
                  : intl.formatMessage(
                      { id: "money.organisation.you" },
                      { name: isolate(answer.value.name) },
                    )}
              </Text>
            )}
            <Text testID="receiving">
              {onlyPays && answer.value.state === "enabled"
                ? intl.formatMessage(
                    { id: "money.organisation.enabledToPay" },
                    { isHidden: answer.value.isHidden ? "yes" : "no" },
                  )
                : intl.formatMessage({
                    id:
                      answer.value.isHidden && answer.value.state === "enabled"
                        ? "money.organisation.enabledHidden"
                        : answer.value.state === "not_begun" || answer.value.state === "enabled"
                          ? `${words}.${answer.value.state}`
                          : `money.receive.${answer.value.state}`,
                  })}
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
        {newUntil !== null && (state === "not_begun" || state === "pending") && (
          <NewDevice until={newUntil} />
        )}
        {newUntil === null && (state === "not_begun" || state === "pending") && (
          <Text>{intl.formatMessage({ id: "money.receive.checkBank" })}</Text>
        )}
        {problem !== undefined && <ProblemNotice problem={problem} testID="money-problem" />}
      </Panel>
      {state === "not_begun" && newUntil === null && (
        <Panel gap="lg">
          <CountryChoice
            question={`${words}.country`}
            countries={countries}
            country={country}
            onChoose={setCountry}
            disabled={asking}
          />
          <Checkbox
            label={intl.formatMessage({
              id: organisation === undefined ? "money.adult" : "money.organisation.mayAct",
            })}
            checked={adult}
            onChange={setAdult}
            disabled={asking}
          />
          <Checkbox
            label={intl.formatMessage({ id: `${words}.notice` })}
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
            money={money}
            state={state}
            disabled={asking}
            newUntil={newUntil}
            onProvider={() => void go(money.continueReceiving)}
          />
          <GoalPanel
            api={money}
            of={organisation === undefined ? "person" : "organisation"}
            able={state === "enabled" && !isHidden && !onlyPays}
            onlyPays={onlyPays}
          />
          {/* Who said yes before can still take it back. */}
          {supporters !== null && (supporters || !onlyPays) && (
            <SupportersPanel
              {...{ api, again }}
              of={organisation ?? api.account}
              shown={supporters}
            />
          )}
          <YearsPanel
            money={money}
            account={organisation ?? api.account}
            saveFile={api.money.saveFile}
          />
        </>
      )}
      {state !== null && state !== "closed" && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.receive.meansTitle" })}
          </Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansGift" })}</Text>
          {COLLABORATIONS_OFFERED && (
            <Text>{intl.formatMessage({ id: "money.receive.meansWork" })}</Text>
          )}
          <Text>{intl.formatMessage({ id: "money.receive.meansProvider" })}</Text>
          <Text>{intl.formatMessage({ id: "money.receive.meansShares" })}</Text>
          <Text>{intl.formatMessage({ id: `${words}.meansPublic` })}</Text>
          {COLLABORATIONS_OFFERED && organisation !== undefined && (
            <Text>{intl.formatMessage({ id: "money.organisation.meansPay" })}</Text>
          )}
        </Panel>
      )}
    </ActionScreen>
  );
}

/** When money leaves the provider for the person's bank, or why none does, and what left. */
function PayoutsPanel({
  money,
  state,
  disabled,
  newUntil,
  onProvider,
}: {
  money: ReceivingApi;
  /** A `pending` account has the way to the provider above, and a `disabled` one none. */
  state: "pending" | "in_review" | "enabled" | "disabled";
  disabled: boolean;
  newUntil: number | null;
  onProvider: () => void;
}) {
  const intl = useIntl();
  const [answer, again] = useRead(money.readPayouts);
  if (answer === null) return null;
  if (!answer.ok) {
    const label = intl.formatMessage({ id: "common.tryAgain" });
    return (
      <ProblemNotice problem={answer.problem} action={{ label, onPress: () => void again() }} />
    );
  }
  const { next, enough, bank, payouts } = answer.value;
  // Also while no money is there: it is time to find out who set it.
  // While the hub says so, whatever the clock here says.
  const isNew =
    bank !== null &&
    state !== "disabled" &&
    (next?.wait === "new_bank" || dateOf(bank.opens_at).getTime() > Date.now());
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
      {typeof next?.at === "number" && next.wait !== "new_bank" && (
        <Text>{intl.formatMessage({ id: "money.payouts.latest" }, { date: dateOf(next.at) })}</Text>
      )}
      {isNew && (
        <Text testID="new-bank">
          {intl.formatMessage(
            { id: "money.payouts.bankIsNew" },
            { since: dateOf(bank.since), opens: dateOf(bank.opens_at) },
          )}
        </Text>
      )}
      {(next?.wait === "bank" || (isNew && state !== "pending")) &&
        (newUntil !== null ? (
          <NewDevice until={newUntil} />
        ) : (
          <>
            <Text>{intl.formatMessage({ id: "money.receive.checkBank" })}</Text>
            <PillButton
              variant={next?.wait === "bank" ? "primary" : "soft"}
              label={intl.formatMessage({ id: "money.toProvider" })}
              disabled={disabled}
              onPress={onProvider}
            />
          </>
        ))}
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

/** Where the person lives or the organisation has its seat, from the countries the hub names, by their names in the reader's language. */
function CountryChoice({
  question,
  countries,
  country,
  onChoose,
  disabled,
}: {
  question: MessageId;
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
      <Text>{intl.formatMessage({ id: question })}</Text>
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
              variant={code === country ? "primary" : "soft"}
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
