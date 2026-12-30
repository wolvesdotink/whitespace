import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { euros } from "./amount";
import { type GivenPayment, isClosed, type Payment, type Receiver } from "./api";
import { leaveFor } from "./leaveFor";
import { type Other, otherName, otherOf } from "./other";
import { MONTHLY_PATH } from "./routes";
import { givenState, isOver } from "./state";
import { useRead } from "./useRead";

/** Who gets a payment that somebody made before, or `null` once the hub names nobody. */
function receiverOf({ recipient, project, platform }: GivenPayment): Receiver | null {
  if (platform) return { platform };
  if (recipient != null) return { recipient };
  return project != null ? { project } : null;
}

/** What became of the payment under way: where the provider sends the browser back. */
export function PaymentScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave();
  const [id] = useState(api.money.underWay);
  return (
    <ActionScreen testID="payment-screen" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "money.payment.title" })}
      </Text>
      {id === null ? (
        <Panel>
          <Text>{intl.formatMessage({ id: "money.payment.none" })}</Text>
        </Panel>
      ) : (
        <PaymentPart api={api} id={id} />
      )}
    </ActionScreen>
  );
}

/**
 * What the hub says became of a payment, read again when the person comes
 * back. One that can still be paid leads on to the same page of the provider,
 * so nobody pays twice.
 */
export function PaymentPart({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [closed, setClosed] = useState(false);
  const [here] = useState(() => new AbortController());
  useEffect(() => () => here.abort(), [here]);
  const [answer, again] = useRead(
    useCallback(async () => {
      const read = await api.money.readPayment(id);
      if (!read.ok) return read;
      if (read.value === null) return { ok: true as const, value: null };
      return { ok: true as const, value: { ...read.value, other: await otherOf(api, read.value) } };
    }, [api, id]),
  );
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const pay = async (payment: Payment) => {
    if (asking) return;
    setAsking(true);
    setProblem(null);
    const page = await api.money.pay(payment);
    if (here.signal.aborted) return;
    if (!page.ok && isClosed(page.problem)) setClosed(true);
    else if (!page.ok) setProblem(page.problem);
    else if (!(await leaveFor(page.value))) setProblem({ kind: "unexpected" });
    await again();
    setAsking(false);
  };
  const held: (GivenPayment & { other: Other }) | null = answer?.ok ? answer.value : null;
  const open = held?.state === "open";
  const over = open && (closed || isOver(held));
  const to = held && receiverOf(held);
  const name = held?.platform
    ? intl.formatMessage({ id: "money.platform.name" })
    : held?.other && isolate(otherName(held.other, intl));
  const price = held && euros(intl, held.amount);
  return (
    <Panel gap="lg" testID="payment">
      {held !== null && (
        <Text variant="title" level={2}>
          {name ? intl.formatMessage({ id: "money.payment.to" }, { price, name }) : price}
        </Text>
      )}
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "money.payment.reading" })}
        </Text>
      ) : answer.ok ? (
        <Text testID="payment-state" aria-live="polite">
          {held === null
            ? intl.formatMessage({ id: "money.payment.unknown" })
            : givenState(intl, held, over)}
        </Text>
      ) : (
        <ProblemNotice problem={answer.problem} />
      )}
      {problem !== null && <ProblemNotice problem={problem} />}
      {open && !over && to !== null && (
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: asking ? "money.opening" : "money.payment.goOn" })}
          onPress={() => {
            const { amount, visibility, terms } = held;
            const [monthly, goal] = [held.monthly != null, held.goal_id ?? null];
            void pay({ id, to, amount, visibility, terms, monthly, goal });
          }}
        />
      )}
      {held?.monthly != null && !open && (
        <PillButton
          label={intl.formatMessage({ id: "money.monthly.title" })}
          {...linkTo(MONTHLY_PATH)}
        />
      )}
      {answer !== null && (!answer.ok || open) && (
        <PillButton
          label={intl.formatMessage({ id: "money.payment.check" })}
          onPress={() => void again()}
        />
      )}
    </Panel>
  );
}
