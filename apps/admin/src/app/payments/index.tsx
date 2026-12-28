import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { router } from "expo-router";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { when } from "../../moderation/words";
import { type List, useCases } from "../../payments/cases";
import { MonthBooks } from "../../payments/MonthBooks";
import { paymentIdIn, reasonText } from "../../payments/words";
import { Heading } from "../../screens/Heading";

const open = (id: string) => router.navigate({ pathname: "/payments/[id]", params: { id } });
const openObjection = (id: string) =>
  router.navigate({ pathname: "/payments/objections/[id]", params: { id } });

/**
 * The objections to parts, whose days run, then the payments the hub cannot
 * decide alone, the oldest first in both, and the way to any other payment.
 */
export default function PaymentCases() {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { announce } = useDevice();
  const { cases, objections, reload, left } = useCases();
  const rows = useRef(new Map<string, ComponentRef<typeof Pressable>>());
  // Back from a payment or an objection, focus goes to its row, after the heading took it.
  useEffect(() => {
    if (left.current !== null) webElement(rows.current.get(left.current))?.focus();
    left.current = null;
  }, [left]);
  const again = async () => {
    if (await reload()) announce("payments.list_read");
  };
  const row = (id: string) => (shown: ComponentRef<typeof Pressable> | null) => {
    if (shown === null) rows.current.delete(id);
    else rows.current.set(id, shown);
  };
  return (
    <>
      <Heading>{t("payments.title")}</Heading>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("payments.read")} onPress={() => void again()} />
      </View>
      <Text variant="title" level={2}>
        {t("objections.title")}
      </Text>
      <Text>{t("objections.intro")}</Text>
      <Unready list={objections} empty="objections.empty" />
      {objections.kind === "ready" && objections.rows.length > 0 && (
        <Panel>
          <View role="list" testID="objections" style={{ gap: theme.space.lg }}>
            {objections.rows.map(({ id, objected_at, answer_by, answered, decide_by }) => (
              <View
                key={id}
                role="listitem"
                style={{ alignItems: "flex-start", gap: theme.space.sm }}
              >
                <Text>
                  {t("objections.row", {
                    date: when(intl, objected_at),
                    answered: `${answered}`,
                    until: when(intl, answer_by),
                    by: when(intl, decide_by),
                  })}
                </Text>
                <PillButton
                  ref={row(id)}
                  role="link"
                  href={`/payments/objections/${id}`}
                  onPress={() => openObjection(id)}
                  label={t("objections.open", { objection: id.slice(0, 8) })}
                />
              </View>
            ))}
          </View>
        </Panel>
      )}
      <Text variant="title" level={2}>
        {t("payments.cases")}
      </Text>
      <Text>{t("payments.intro")}</Text>
      <Unready list={cases} empty="payments.empty" />
      {cases.kind === "ready" && cases.rows.length > 0 && (
        <Panel>
          <View role="list" testID="payments" style={{ gap: theme.space.lg }}>
            {cases.rows.map(({ payment, reasons }) => (
              <View
                key={payment}
                role="listitem"
                style={{ alignItems: "flex-start", gap: theme.space.sm }}
              >
                {reasons.map((reason) => (
                  <Text key={reason}>{reasonText(intl, reason)}</Text>
                ))}
                <PillButton
                  ref={row(payment)}
                  role="link"
                  href={`/payments/${payment}`}
                  onPress={() => open(payment)}
                  label={t("payments.open", { payment: payment.slice(0, 8) })}
                />
              </View>
            ))}
          </View>
        </Panel>
      )}
      <FindPayment />
      <MonthBooks />
    </>
  );
}

/** What stands above the rows of `list`, or in their place. */
function Unready({
  list,
  empty,
}: {
  list: List<unknown>;
  empty: "payments.empty" | "objections.empty";
}) {
  const t = useText();
  if (list.kind === "loading") return <Text>{t("loading")}</Text>;
  if (list.kind === "refused") return <Notice text={t(list.refusal)} />;
  if (list.rows.length === 0) return <Text testID={empty.replace(".", "-")}>{t(empty)}</Text>;
  return list.full ? <Text>{t("payments.full")}</Text> : null;
}

/** Opens any payment by its id, also one that no reason names. Its page says when there is none. */
function FindPayment() {
  const t = useText();
  const theme = useTheme();
  const [text, setText] = useState("");
  const [invalid, setInvalid] = useState(false);
  const find = () => {
    const id = paymentIdIn(text);
    setInvalid(id === null);
    if (id !== null) open(id);
  };
  return (
    <View style={{ gap: theme.space.md }}>
      <Text variant="title" level={2}>
        {t("payments.find")}
      </Text>
      <TextField
        label={t("payments.id")}
        hint={t("payments.id_hint")}
        {...(invalid && { error: t("payments.id_invalid") })}
        value={text}
        onChangeText={setText}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        onSubmitEditing={find}
      />
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("payments.find_open")} onPress={find} />
      </View>
    </View>
  );
}
