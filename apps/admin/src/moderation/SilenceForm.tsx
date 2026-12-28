// The form for a letter of an authority that changes until when nobody tells
// the person of its order.

import type { ApiFailure } from "@whitespace/api-client";
import { systemClock } from "@whitespace/crypto";
import { Panel, PillButton, Text, TextField, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { SendControls, useSending } from "./form";
import {
  type Letter,
  letterErrorAt,
  letterSentOf,
  type NewSilence,
  silenceOf,
  timeText,
} from "./order";
import { when } from "./words";

/** A button that opens the form. `until` is the day that holds now. */
export function SilenceForm<V>({
  until,
  of,
  request,
  name = (label) => label,
  onChanged,
}: {
  until: number | null;
  /** The kind of order: the hub tells of one against content by itself once the day is over, and of one for information never. */
  of: "orders" | "information";
  request: (
    body: NewSilence,
    signal: AbortSignal,
  ) => Promise<{ readonly ok: true; readonly data: V } | ApiFailure>;
  /** The name screen readers hear for each button. */
  name?: (label: string) => string;
  onChanged: (view: V) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const { announce } = useDevice();
  const [letter, setLetter] = useState<Letter | null>(null);
  const [errors, setErrors] = useState<readonly (keyof Letter)[]>([]);
  const form = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(request, letterSentOf, {
    done: (changed: V) => {
      announce("orders.silence_done");
      setLetter(null);
      sending.reset();
      onChanged(changed);
    },
    first: () => undefined,
    field: (field) => setErrors([field]),
  });
  const open = letter !== null;
  useEffect(() => {
    if (open) webElement(form.current)?.focus();
  }, [open]);
  if (letter === null) {
    const label = t(until === null ? "orders.silence_set" : "orders.silence_change");
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={label}
          name={name(label)}
          onPress={() => setLetter({ until: until === null ? "" : timeText(until), reference: "" })}
        />
      </View>
    );
  }
  const text = (field: keyof Letter, label: string, hint?: string) => {
    const error = letterErrorAt(field, errors);
    return (
      <TextField
        testID={`silence-${field}`}
        label={label}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error: t(error) })}
        value={letter[field]}
        onChangeText={(value) => {
          setLetter({ ...letter, [field]: value });
          setErrors(errors.filter((wrong) => wrong !== field));
          sending.clear();
        }}
        autoCorrect={false}
        disabled={sending.stage.kind !== "editing"}
      />
    );
  };
  const ask = () => {
    const body = silenceOf(letter);
    if ("silent_until" in body) sending.ask(body);
    else setErrors(body);
  };
  return (
    <Panel gap="lg">
      <View ref={form} tabIndex={-1}>
        <Text>{t("orders.silence_letter")}</Text>
      </View>
      {text(
        "until",
        t("orders.silence"),
        t(of === "orders" ? "orders.silence_letter_hint" : "information.silence_hint"),
      )}
      {text("reference", t("orders.silence_reference"))}
      <SendControls
        sending={sending}
        question={({ silent_until }) =>
          t(`${of}.silence_question`, {
            over: silent_until > systemClock() ? "no" : "yes",
            until: when(intl, silent_until),
          })
        }
        words={{
          submit: "orders.silence_submit",
          confirm: "orders.silence_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        name={name}
        onSubmit={ask}
      />
    </Panel>
  );
}
