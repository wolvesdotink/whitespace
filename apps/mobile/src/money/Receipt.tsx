import type { components } from "@whitespace/api-client";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { type LegalText, useLegalText } from "../legal/useLegalText";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { dateOf } from "../statements/sentences";
import { euros } from "./amount";
import type { GivenPayment } from "./api";
import { type Other, otherName } from "./other";
import { givenState } from "./state";

type Props = {
  api: AccountApi;
  payment: GivenPayment;
  /** Whom the payment is for, or `null` if their account is deleted or it is the platform. */
  to: Other;
  /** When the hub said where the payment stands, in Unix seconds. */
  asOf: number;
};

/** The way to a payment's receipt, which opens in place, so that no address tells of a payment. */
export function Receipt(props: Props) {
  const intl = useIntl();
  const [open, setOpen] = useState(false);
  const { amount, paid_at } = props.payment;
  return (
    <>
      <PillButton
        label={intl.formatMessage({ id: NAMED_LABELS.receipt.label })}
        name={intl.formatMessage(
          { id: NAMED_LABELS.receipt.name },
          { amount: euros(intl, amount), date: dateOf(paid_at ?? 0) },
        )}
        expanded={open}
        onPress={() => setOpen(!open)}
      />
      {open && <Opened {...props} />}
    </>
  );
}

/** The receipt, and the button that saves the same words as a file. */
function Opened({ api, payment, to, asOf }: Props) {
  const intl = useIntl();
  const { state, retry } = useLegalText("legal-notice");
  const [problem, setProblem] = useState<Problem | null>(null);
  const { id, amount, commission, paid_at, state: stands } = payment;
  const kept = euros(intl, commission ?? 0);
  if (state.kind === "loading") {
    return <Text aria-live="polite">{intl.formatMessage({ id: "legal.loading" })}</Text>;
  }
  if (state.kind === "error") {
    const action = { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry };
    return <ProblemNotice problem={state.problem} action={action} />;
  }
  // The id says who it was even when no profile does.
  const profile = to?.kind === "account" && to.byline.kind === "profile" ? to.byline.profile : null;
  const known = profile ? `@${profile.handle}` : to?.id;
  const name = payment.platform
    ? intl.formatMessage({ id: "money.platform.name" })
    : to && isolate(`${otherName(to, intl)} (${known})`);
  const lines = [
    intl.formatMessage({ id: "money.receipt.date" }, { date: dateOf(paid_at ?? 0) }),
    intl.formatMessage({ id: "money.receipt.amount" }, { amount: euros(intl, amount) }),
    // The commission went back with the rest, also if that refund failed later.
    // The platform takes none of a gift to itself.
    ...(payment.platform || (payment.gone_back != null && stands !== "partly_given_back")
      ? []
      : [intl.formatMessage({ id: "money.receipt.commission" }, { commission: kept })]),
    name === null
      ? intl.formatMessage({ id: "money.receipt.toDeleted" })
      : intl.formatMessage({ id: "money.receipt.to" }, { name }),
    intl.formatMessage(
      { id: "money.receipt.asOf" },
      { date: dateOf(asOf), state: givenState(intl, payment) },
    ),
    intl.formatMessage({ id: "money.receipt.number" }, { id }),
    intl.formatMessage({ id: "money.receipt.noInvoice" }),
    intl.formatMessage({ id: "money.receipt.by" }),
    ...(state.kind === "ready" ? linesOf(state.text) : [intl.formatMessage({ id: "legal.none" })]),
  ];
  const save = async () => {
    const text = [intl.formatMessage({ id: "money.receipt.title" }), ...lines].join("\n\n");
    const bytes = new TextEncoder().encode(`${text}\n`);
    try {
      setProblem(null);
      await api.money.saveFile?.({ name: `whitespace-${id}.txt`, mediaType: "text/plain", bytes });
    } catch {
      setProblem({ kind: "unexpected" });
    }
  };
  return (
    <>
      {lines.map((line, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: the lines of a receipt never move.
        <Text key={index} selectable>
          {line}
        </Text>
      ))}
      {problem !== null && <ProblemNotice problem={problem} />}
      {api.money.saveFile !== undefined && (
        <PillButton
          label={intl.formatMessage({ id: "money.receipt.save" })}
          onPress={() => void save()}
        />
      )}
    </>
  );
}

/** A legal text without its shape: one line for each block and each item of a list. */
function linesOf({ blocks }: LegalText): string[] {
  const words = (runs: readonly components["schemas"]["LegalRun"][]) =>
    runs.map(({ text }) => text).join("");
  return blocks.flatMap((block) =>
    block.kind === "paragraph"
      ? words(block.runs)
      : block.kind === "list"
        ? block.items.map((item) => `- ${words(item)}`)
        : block.text,
  );
}
