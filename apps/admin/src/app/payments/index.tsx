import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { router } from "expo-router";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { useCases } from "../../payments/cases";
import { paymentIdIn, reasonText } from "../../payments/words";
import { Heading } from "../../screens/Heading";

const open = (id: string) => router.navigate({ pathname: "/payments/[id]", params: { id } });

/** The payments the hub cannot decide alone, the oldest first, and the way to any other. */
export default function PaymentCases() {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { announce } = useDevice();
  const { cases, reload, left } = useCases();
  const rows = useRef(new Map<string, ComponentRef<typeof Pressable>>());
  // Back from a payment, focus goes to its row, after the heading took it.
  useEffect(() => {
    if (left.current !== null) webElement(rows.current.get(left.current))?.focus();
    left.current = null;
  }, [left]);
  const again = async () => {
    if (await reload()) announce("payments.list_read");
  };
  return (
    <>
      <Heading>{t("payments.title")}</Heading>
      <Text>{t("payments.intro")}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("payments.read")} onPress={() => void again()} />
      </View>
      {cases.kind === "loading" && <Text>{t("loading")}</Text>}
      {cases.kind === "refused" && <Notice text={t(cases.refusal)} />}
      {cases.kind === "ready" && cases.rows.length === 0 && (
        <Text testID="payments-empty">{t("payments.empty")}</Text>
      )}
      {cases.kind === "ready" && cases.full && <Text>{t("payments.full")}</Text>}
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
                  ref={(row) => {
                    if (row === null) rows.current.delete(payment);
                    else rows.current.set(payment, row);
                  }}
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
    </>
  );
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
