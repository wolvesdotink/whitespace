import { PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";

/**
 * Removes the staff key and the staff id from this browser, after a
 * question that says an owner should also revoke the key. The question
 * takes the button's place and takes focus; cancelling gives focus back.
 */
export function ForgetDevice() {
  const t = useText();
  const theme = useTheme();
  const { forget } = useDevice();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const question = useRef<ComponentRef<typeof View>>(null);
  const trigger = useRef<ComponentRef<typeof Pressable>>(null);
  const asked = useRef(false);
  useEffect(() => {
    if (asking) webElement(question.current)?.focus();
    else if (asked.current) webElement(trigger.current)?.focus();
    asked.current = asking;
  }, [asking]);
  if (!asking) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton ref={trigger} label={t("forget.ask")} onPress={() => setAsking(true)} />
      </View>
    );
  }
  return (
    <View style={{ gap: theme.space.md }}>
      <View ref={question} tabIndex={-1}>
        <Text role="alert">{t("forget.question")}</Text>
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton label={t("forget.cancel")} onPress={() => setAsking(false)} disabled={busy} />
        <PillButton
          label={t("forget.confirm")}
          disabled={busy}
          onPress={() => {
            setBusy(true);
            void forget();
          }}
        />
      </View>
    </View>
  );
}
