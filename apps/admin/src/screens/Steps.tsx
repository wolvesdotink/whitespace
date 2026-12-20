// The steps before the hub accepts this device: make a key, then enter the
// staff id an owner gave for it.

import { Notice, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useState } from "react";
import { View } from "react-native";
import { type Step, useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { parseStaffId } from "../staff/staffId";
import { ForgetDevice } from "./ForgetDevice";
import { Heading } from "./Heading";

type Before = Exclude<Step, { kind: "signed_in" }>;

export function Steps({ step }: { step: Before }) {
  const t = useText();
  switch (step.kind) {
    case "loading":
      return <Text>{t("loading")}</Text>;
    case "unavailable":
      return (
        <>
          <Heading>{t("unavailable.title")}</Heading>
          <Text>{t(step.reason === "no_hub" ? "unavailable.no_hub" : "unavailable.failed")}</Text>
        </>
      );
    case "no_key":
      return <KeyStep />;
    case "staff_id":
      return <StaffIdStep step={step} />;
  }
}

function KeyStep() {
  const t = useText();
  const { makeKey } = useDevice();
  const [busy, setBusy] = useState(false);
  return (
    <>
      <Heading>{t("key.title")}</Heading>
      <Text>{t("key.intro")}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          variant="primary"
          label={t("key.make")}
          disabled={busy}
          onPress={() => {
            setBusy(true);
            void makeKey();
          }}
        />
      </View>
    </>
  );
}

function StaffIdStep({ step }: { step: Extract<Step, { kind: "staff_id" }> }) {
  const t = useText();
  const theme = useTheme();
  const { signIn, announce } = useDevice();
  const [text, setText] = useState(step.tried);
  const [invalid, setInvalid] = useState(false);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    const staffId = parseStaffId(text);
    setInvalid(staffId === null);
    if (staffId === null) return;
    setBusy(true);
    await signIn(staffId);
    setBusy(false);
  };
  const copy = () => {
    navigator.clipboard.writeText(step.keyText).then(
      () => announce("key.copied"),
      () => announce("key.copy_failed"),
    );
  };
  return (
    <>
      <Heading>{t("staff_id.title")}</Heading>
      <Panel>
        <Text>{t("staff_id.hand_over")}</Text>
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("key.copy")} onPress={copy} />
        </View>
      </Panel>
      {step.refusal !== null && !busy && <Notice text={t(step.refusal)} />}
      <View style={{ gap: theme.space.md }}>
        <TextField
          label={t("staff_id.label")}
          hint={t("staff_id.hint")}
          {...(invalid && { error: t("staff_id.invalid") })}
          value={text}
          onChangeText={setText}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          onSubmitEditing={() => void submit()}
        />
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            variant="primary"
            label={t("staff_id.submit")}
            disabled={busy}
            onPress={() => void submit()}
          />
        </View>
      </View>
      {/* Last, so the long key does not push the controls out of view. */}
      <Panel>
        <Text variant="caption" tone="muted">
          {t("staff_id.public_key")}
        </Text>
        <Text selectable testID="public-key">
          {step.keyText}
        </Text>
      </Panel>
      <ForgetDevice />
    </>
  );
}
