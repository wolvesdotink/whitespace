import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { router, useLocalSearchParams } from "expo-router";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { plain, when } from "../../moderation/words";
import { ActionForm } from "../../payments/ActionForm";
import { useCases } from "../../payments/cases";
import {
  actionLabel,
  money,
  type PaymentView,
  reasonText,
  supporterText,
  wordsFor,
} from "../../payments/words";
import { Heading } from "../../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../../staff/refusal";

export default function Payment() {
  const { id = "" } = useLocalSearchParams<{ id: string }>();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  return <PaymentScreen key={id} id={id} client={step.client} />;
}

/** One payment: why it needs somebody, where its money is, what happened, and what is possible now. */
function PaymentScreen({ id, client }: { id: string; client: StaffClient }) {
  const t = useText();
  const { announce, readMe } = useDevice();
  const { reload, left } = useCases();
  const [view, setView] = useState<PaymentView | null>(null);
  // Why the newest read failed. What was read before it stays, with the form.
  const [refusal, setRefusal] = useState<Refusal | "payments.not_found" | null>(null);
  const [request, setRequest] = useState({ asked: false });
  // What became of the action sent last. Each one starts an empty form.
  const [told, setTold] = useState<{ text: "payments.done" | "payments.first" } | null>(null);
  const [forms, setForms] = useState(0);
  const abort = useRef(new AbortController());
  const note = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    left.current = id;
  }, [left, id]);
  useEffect(() => {
    const own = new AbortController();
    abort.current = own;
    void client.paymentCase(id, own.signal).then((answer) => {
      if (own.signal.aborted) return;
      if (answer.ok) {
        setView(answer.data);
        setRefusal(null);
        if (request.asked) announce("payments.one_read");
        return;
      }
      const { error } = answer;
      const missing = error.kind === "problem" && error.is("payment_not_found");
      const why = missing ? "payments.not_found" : refusalOf(error);
      setRefusal(why);
      if (readsMeAgain(why)) void readMe();
    });
    return () => own.abort();
  }, [client, id, request, announce, readMe]);
  useEffect(() => {
    if (told !== null) webElement(note.current)?.focus();
  }, [told]);
  const theme = useTheme();
  return (
    <>
      <Heading>{t("payments.one_title")}</Heading>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          role="link"
          href="/payments"
          onPress={() => router.navigate("/payments")}
          label={t("payments.back")}
        />
        <PillButton
          label={t("payments.read_one")}
          onPress={() => {
            setTold(null);
            setRequest({ asked: true });
          }}
        />
      </View>
      {told !== null && (
        <View ref={note} tabIndex={-1} testID="payment-note">
          <Text>{t(told.text)}</Text>
        </View>
      )}
      {view === null && refusal === null && <Text>{t("loading")}</Text>}
      {refusal !== null && <Notice text={t(refusal)} />}
      {view !== null && (
        <>
          <Now id={id} view={view} />
          <History view={view} />
          <ActionForm
            key={forms}
            client={client}
            payment={id}
            view={view}
            onDone={(after) => {
              // Its answer is newer than that of a read still out.
              abort.current.abort();
              setView(after);
              setRefusal(null);
              setTold({ text: "payments.done" });
              setForms(forms + 1);
              void reload();
            }}
            onFirst={() => {
              setTold({ text: "payments.first" });
              setForms(forms + 1);
              setRequest({ asked: true });
              void reload();
            }}
          />
        </>
      )}
    </>
  );
}

function Now({ id, view }: { id: string; view: PaymentView }) {
  const t = useText();
  const intl = useIntl();
  const owed = money(intl, view.refund_owed, view.currency);
  const supporter = supporterText(intl, view);
  return (
    <Panel testID="payment-now">
      <Text variant="title" level={2}>
        {money(intl, view.amount, view.currency)}
      </Text>
      <Text variant="caption" tone="muted" selectable>
        {t("payments.id_of", { id: plain(id) })}
      </Text>
      {view.reasons.length === 0 && <Text>{t("payments.no_reason")}</Text>}
      {view.reasons.map((reason) => (
        <Text key={reason}>{reasonText(intl, reason)}</Text>
      ))}
      {supporter !== null && <Text>{supporter}</Text>}
      <Text>{t(`payments.transfer.${view.transfer ?? "none"}`)}</Text>
      {view.refund_owed > 0 && <Text>{t("payments.owed", { amount: owed })}</Text>}
      {view.recipient_deleted && <Text>{t("payments.recipient_deleted")}</Text>}
      {view.suspended && <Text>{t("payments.suspended", wordsFor(view))}</Text>}
    </Panel>
  );
}

/** What the hub tells of the past: when the payment began, and what staff did, the oldest first. */
function History({ view }: { view: PaymentView }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  return (
    <Panel>
      <Text variant="title" level={2}>
        {t("payments.history")}
      </Text>
      <View role="list" testID="payment-history" style={{ gap: theme.space.md }}>
        <View role="listitem">
          <Text variant="caption" tone="muted">
            {when(intl, view.opened_at)}
          </Text>
          <Text>{t("payments.opened")}</Text>
        </View>
        {view.actions.map(({ staff, action, reason, at }, index) => {
          const label = actionLabel(action);
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: the hub only adds at the end
            <View key={index} role="listitem">
              <Text variant="caption" tone="muted">
                {t("payments.by", { at: when(intl, at), staff })}
              </Text>
              <Text>{label === null ? plain(action) : t(label, wordsFor(view))}</Text>
              <Text>{t("payments.because", { reason: plain(reason) })}</Text>
            </View>
          );
        })}
      </View>
    </Panel>
  );
}
